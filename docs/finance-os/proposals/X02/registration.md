# X02 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; the lane itself touches
nothing outside `apps/core/src/finance/treasury/*`,
`apps/core/tests-container/tests/finance_treasury.rs`, and
`docs/finance-os/proposals/X02/*`. The module compiles and verifies today
via the `#[path]`-include shim inside the container test — identical bytes
to the post-wiring build (`super::` resolves under `finance::treasury`,
`crate::` through the test's shim tree; `crate::finance::treasury::*`
maps the included module onto itself exactly as `pub mod treasury` will).

## 1. `apps/core/src/finance/mod.rs`

```rust
pub mod treasury;
```

One line, next to the other `pub mod` declarations. The module's own
`mod.rs` carries the doc comment; public surface is
`finance::treasury::{TreasuryError, service::* fns, types::{command constants + spec structs}, ddl::TENANT_DDL, projection::{manifest_of, replay_projection}}`
— commands `treasury.cash_accounts.declare`,
`treasury.assumptions.register`, `treasury.assumptions.withdraw`,
`treasury.forecast.run`, `treasury.scenario.evaluate`,
`treasury.suggestions.propose`, `treasury.suggestions.apply`, plus
`audit:read` read APIs (`cash_positions`, `get_forecast`,
`list_forecast_runs`, `list_scenario_evaluations`, `list_suggestions`,
`list_cash_accounts`, `list_assumptions`).

## 2. `apps/core/migrations/tenant_template/` — allocate + register

Request: **tenant_template `000145`** (integration head is `000144`).
Migration package
`docs/finance-os/proposals/X02/migrations/m20261003_0000ALLOCATE_create_finance_treasury.{rs,sql}`
— rename `0000ALLOCATE` → the allocated revision, register the `mod` +
`Box::new(...)` lines next to the `m20261003_000144` entries in
`apps/core/migrations/tenant_template/src/lib.rs`. The `.sql` is
byte-identical to
`apps/core/src/finance/treasury/migrations/tenant.sql`
(`include_str!`ed as `finance::treasury::ddl::TENANT_DDL`).

DDL is idempotent (`CREATE TABLE IF NOT EXISTS`, `CREATE OR REPLACE
FUNCTION`, `DROP TRIGGER IF EXISTS` + `CREATE TRIGGER`,
`CREATE INDEX IF NOT EXISTS`); VARCHAR+CHECK vocabulary — no new enum
types, no DO-block enums needed, no `CREATE INDEX CONCURRENTLY`. All
state is append-only: `treasury_cash_accounts`, `treasury_assumptions`,
`treasury_forecast_runs`, `treasury_forecast_lines`,
`treasury_scenario_evaluations`, and `treasury_suggestion_events` reject
UPDATE + DELETE via the shared `tr_append_only()` guard;
`treasury_suggestions` is the single mutable-header table — its
`tr_suggestions_guard()` freezes `entity_id`/`book_id`/`currency`/
`amount`/`intent_id` and enforces `row_version` +1 CAS, so concurrent
applies serialize deterministically.

## 3. `tests-container/tests/schema_diff.rs` — fold-ins (if the suite diffs)

Seven new tenant tables — `treasury_cash_accounts`,
`treasury_assumptions`, `treasury_forecast_runs`,
`treasury_forecast_lines`, `treasury_scenario_evaluations`,
`treasury_suggestions`, `treasury_suggestion_events` — plus their
indexes/triggers. If schema_diff asserts on a table allow-list rather
than the frozen golden set, add the seven names; the tables are additive
and change no existing column, index, or trigger.

## 4. Command-registry wiring

Commands self-describe through the same `uow::execute` envelope the other
lanes use; the only registry surface is the capability map if it is an
explicit table rather than derive-from-ctx:

| Command | Capability |
|---|---|
| `treasury.cash_accounts.declare` | `policy:manage` |
| `treasury.assumptions.register` | `policy:manage` |
| `treasury.assumptions.withdraw` | `policy:manage` |
| `treasury.forecast.run` | `report:export` |
| `treasury.scenario.evaluate` | `report:export` |
| `treasury.suggestions.propose` | `payment:prepare` |
| `treasury.suggestions.apply` | `payment:prepare` |

All seven run at `contract_version = 1`, `posting = None`. Read APIs are
not commands — they take `(registry, ctx, …)` directly under
`audit:read`, consistent with the other lanes' read surface.

## 5. Fixture / harness notes

- `finance_treasury.rs` extends the shared fixture DDL list with
  `treasury::ddl::TENANT_DDL` — no harness changes needed; every table
  is created under `IF NOT EXISTS` on the per-test tenant schema.
- No new secrets, env vars, providers, or network egress. FX conversion
  reads `fx::rates::resolve` only (stored rates with provenance);
  intents flow through `settlements::intents::prepare` (C05) only.
- `SnapshotToken` is imported from
  `finance::reporting::sme::types::SnapshotToken` — the `snap` module's
  re-export is private; the shim maps that path verbatim.
