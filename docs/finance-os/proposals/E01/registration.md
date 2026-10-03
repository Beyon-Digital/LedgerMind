# E01 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; nothing else in the lane
touches those files. The module compiles standalone today via the
`#[path]`-include shim inside
`apps/core/tests-container/tests/finance_fx.rs` — identical bytes to the
post-wiring build (`super::` resolves under `fx`, `crate::` through the
test's shim tree).

## 1. `apps/core/src/finance/mod.rs`

```rust
pub mod fx;
```

(add the line alphabetically between `evidence` and `integrations`/`ledger`
per the module's ordering; `finance/fx/mod.rs` carries its own doc-comment.)

## 2. `apps/core/migrations/tenant_template/` — allocate + register

Request: **tenant_template `000134`**. Migration package
`docs/finance-os/proposals/E01/migrations/m20261003_0000ALLOCATE_create_finance_fx.{rs,sql}`
— rename `0000ALLOCATE` → the allocated revision, register the `mod` +
`Box::new(...)` lines next to the K04 `m20261003_000133` entries in
`apps/core/migrations/tenant_template/src/lib.rs`. The `.sql` is
byte-identical to `apps/core/src/finance/fx/migrations/tenant.sql`
(`include_str!`ed as `finance::fx::ddl::TENANT_DDL`).

DDL is idempotent (`CREATE TABLE IF NOT EXISTS`, `DO $$` widening block,
`CREATE OR REPLACE FUNCTION`, `DROP TRIGGER IF EXISTS` + `CREATE TRIGGER`);
VARCHAR+CHECK vocab — no new enum types, no `CREATE INDEX CONCURRENTLY`.

- The DO block widens the unnamed inline CHECK on
  `account_role_mappings.account_role` (C01, VARCHAR(31)) — drops the
  constraint discovered via `pg_get_constraintdef ILIKE '%AR_CONTROL%'` and
  re-adds `account_role_mappings_role_check` with the existing ten-role
  vocabulary plus `FX_GAIN_REALIZED`, `FX_LOSS_REALIZED`,
  `FX_UNREALIZED_GAIN`, `FX_UNREALIZED_LOSS` (C06 widening precedent; fx
  resolves roles by string so no C01 enum edit is needed).
- `fx_append_only()` — `BEFORE UPDATE OR DELETE` deny on
  `fx_rate_versions`, `fx_rates`, `fx_conversions`, `fx_revaluation_lines`.
- `fx_run_guard()` — `fx_revaluation_runs`: `row_version` +1 CAS, frozen
  natural key (entity/book/policy_version/as_of), lifecycle edge
  `POSTED → REVERSED` only, write-once reversal stamps
  (`reversed_at`/`reversed_command_id`/`reversal_reason`/
  `reversal_journal_id`); `reversal_journal_id` must be NULL iff
  `journal_id` is NULL (all-zero adjustment runs post no journal).

No `global_catalog` migration is needed — no new capability names (see
contract-impact.md); the controller's **`000005`** slot stays unused.

## 3. Command dispatch table

| `command_type` | handler (`fx::service`) | capability | posting scope | `CommandTarget` |
|---|---|---|---|---|
| `fx.rates.publish` | `publish_rates` | `policy:manage` | — | — |
| `fx.rates.manual` | `publish_manual` | `journal:adjust` | — | — |
| `fx.receipt.record` | `record_receipt` | `payment:record` | book + date | — |
| `fx.payment.record` | `record_payment` | `payment:record` | book + date | — |
| `fx.unapplied.apply` | `apply_unapplied` | `payment:record` | book + date | `payment_records/{payment_id}` + `expected_version` |
| `fx.allocation.reverse` | `reverse_allocation` | `payment:reconcile` | book + date | `allocation_events/{allocation_id}` |
| `fx.revaluation.run` | `run_revaluation` | `journal:adjust` | book + date | — |
| `fx.revaluation.reverse` | `reverse_revaluation` | `journal:adjust` | book + date | `fx_revaluation_runs/{revaluation_id}` |

Reads: `service::get_rate_version`, `service::get_revaluation` gate on
`party:read`.

Command-name constants live at `finance::fx::types::command`
(`RATES_PUBLISH`, `RATES_MANUAL`, `RECEIPT_RECORD`, `PAYMENT_RECORD`,
`UNAPPLIED_APPLY`, `ALLOCATION_REVERSE`, `REVALUATION_RUN`,
`REVALUATION_REVERSE`). `contract_version` = `types::CONTRACT_V1` (`1`).

## 4. Issue-path wiring (wired-issue conversion — the E01 gate)

`commercial::documents::issue.rs:262-269` currently short-circuits
non-functional documents with `DocumentError::rate_required`. Once fx is
wired, replace that block with:

```rust
let bound = finance::fx::rates::require_bound(
    tx, &ctx.entity_id(), &document_currency, &functional_currency,
    spec.rate_version_id, &issue_date,
)
.await?;
let conv = finance::fx::issue::convert_document(&calc, &document_currency, &bound, journal_id)?;
```

`convert_document` produces the fully-converted `CalculatedDocument`
(every leg + tax component converted at the bound rate, HALF_EVEN,
per-leg rounding residuals summed onto the conversion row) used to build
the issue plan's functional legs — header totals stay in transaction
currency on the document row itself; only the journal and the carry bind
go functional. After `commit_journal`, call
`fx::carry::bind_issue(tx, inv, book_id, &bound, &conv, &open_item_id, &header_id, &accounting_date)`
per open item so `fx_conversions` carries the ISSUE leg that
`settle_item_leg`/`revaluation` later require (`has_issue_conversion`
gate → `RATE_REQUIRED`-family failure on foreign-currency items issued
without a bound rate).

## 5. Payments.rs boundary (shared-surface note, no edit requested)

`settlements::payments::record` short-circuits same-currency money; fx
money lands on `fx.receipt.record`/`fx.payment.record` instead — no C05
file edit is required from this lane. The controller may later route
non-functional `payments.*` calls to `feature_unavailable` pointing at the
fx commands; until then both surfaces coexist (E01 records under its own
command names so replay/pinning semantics stay inside fx tables).

## 6. Effect kinds staged by the module (uow `NewEffect.effect_kind`)

`FX_RATE_VERSION`, `FX_CONVERSION`, `PAYMENT_RECORD`,
`SETTLEMENT_SOURCE`, `ALLOCATION_EVENT`, `BOOK_JOURNAL`,
`FX_REVALUATION_RUN`, `WORK_ITEM` — published per command as business
ids + effect rows; no new outbox machinery. The two `FX_*` kinds are new
string vocab only (effect_kind is VARCHAR, no CHECK).

## 7. Multi-currency allocations remain disabled

`fx.*` commands settle one currency at a time: the open item's currency
must equal the payment currency (`FORBIDDEN currency_mismatch` in
`require_declared_*`). Cross-currency allocation (pay USD against EUR
items) stays unavailable — no fallback was wired; a request for it is a
`FEATURE_UNAVAILABLE` until a later lane enables it.

## 8. Migration ids requested

| target | id | file |
|---|---|---|
| `tenant_template` | `000134` | `migrations/m20261003_0000ALLOCATE_create_finance_fx.{rs,sql}` |
| `global_catalog` | — | none needed |
