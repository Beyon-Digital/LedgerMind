# X01 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; the lane itself touches
nothing outside `apps/core/src/finance/controls/*`,
`apps/core/tests-container/tests/finance_controls.rs`, and
`docs/finance-os/proposals/X01/*`. The module compiles and verifies today
via the `#[path]`-include shim inside the container test — identical bytes
to the post-wiring build (`super::` resolves under `finance::controls`,
`crate::` through the test's shim tree; `crate::finance::controls::*`
maps the included module onto itself exactly as `pub mod controls` will).

## 1. `apps/core/src/finance/mod.rs`

```rust
pub mod controls;
```

One line, next to the other `pub mod` declarations. The module's own
`mod.rs` carries the doc comment; public surface is
`finance::controls::{ControlError, service::* types, ddl::TENANT_DDL}` —
commands `controls.seed`, `controls.definitions.register`,
`controls.evaluate`, `controls.alerts.acknowledge` plus `audit:read` read
APIs (`health`, `list_findings`, `get_finding`, `list_evaluations`,
`list_definitions`).

## 2. `apps/core/migrations/tenant_template/` — allocate + register

Request: **tenant_template `000140`** (integration head is `000139`).
Migration package
`docs/finance-os/proposals/X01/migrations/m20261003_0000ALLOCATE_create_finance_controls.{rs,sql}`
— rename `0000ALLOCATE` → the allocated revision, register the `mod` +
`Box::new(...)` lines next to the `m20261003_000139` entries in
`apps/core/migrations/tenant_template/src/lib.rs`. The `.sql` is
byte-identical to
`apps/core/src/finance/controls/migrations/tenant.sql`
(`include_str!`ed as `finance::controls::ddl::TENANT_DDL`).

DDL is idempotent (`CREATE TABLE IF NOT EXISTS`, `CREATE OR REPLACE
FUNCTION`, `DROP TRIGGER IF EXISTS` + `CREATE TRIGGER`,
`CREATE INDEX IF NOT EXISTS`); VARCHAR+CHECK vocabulary — no new enum
types, no DO-block enums needed, no `CREATE INDEX CONCURRENTLY`. Guard
functions follow the C05/P10 conventions: `row_version` +1 CAS + frozen
identity columns on `control_definitions` / `control_threshold_policies`
/ `control_findings`; `control_threshold_policies` is insert-only for
revisions (no deletes, frozen params — only `effective_to` moves);
`control_evaluations` is strictly append-only (no UPDATE, no DELETE);
`control_findings.resolved_at` is write-once-per-episode (a resolve may
only ever be *cleared* by a material-change reopen, never rewritten).

## 3. `tests-container/tests/schema_diff.rs` — fold-ins (if the suite diffs)

Four new tenant tables —
`control_definitions`, `control_threshold_policies`,
`control_evaluations`, `control_findings` — plus their indexes/triggers.
If schema_diff asserts on a table allow-list rather than the frozen
golden set, add the four names; the tables are additive and change no
existing column, index, or trigger.

## 4. Router/command wiring — none required

No new command types outside the four `controls.*` strings declared in
`types::command`. Every mutation runs through
`finance::commands::uow::execute` + `policy:manage`; every read runs
through `audit:read`. Nothing to add to `ledger/command.rs` or the root
router — the lane's service functions are the integration surface.

## 5. `docs/finance-os/migrations.json`, `TASKS.md`, `progress.json`

Controller-owned bookkeeping — X01 (financial-controls) marks complete
once registration lands.
