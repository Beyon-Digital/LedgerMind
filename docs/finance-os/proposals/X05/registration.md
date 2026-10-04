# X05 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; the lane itself touches
nothing outside `apps/core/src/finance/extensions/*`,
`apps/core/tests-container/tests/finance_extensions.rs`, and
`docs/finance-os/proposals/X05/*`. The module compiles and verifies today
via the `#[path]`-include shim inside the container test — identical bytes
to the post-wiring build (`super::` resolves under `finance::extensions`,
`crate::` through the test's shim tree; `crate::finance::extensions::*`
maps the included module onto itself exactly as `pub mod extensions` will).

## 1. `apps/core/src/finance/mod.rs`

```rust
pub mod extensions;
```

One line, next to the other `pub mod` declarations. The module's own
`mod.rs` carries the doc comment; public surface is
`finance::extensions::{ExtensionError, TRUSTED_MODULES, manifest::*, service::*, types::*, ddl::TENANT_DDL}`
— commands `extensions.packs.register`, `extensions.config.append`,
`extensions.config.review`, `extensions.packs.activate`,
`extensions.packs.suspend` plus `audit:read` read APIs (`list_packs`,
`get_pack`, `list_capabilities`, `capability_for`, `list_activations`).

## 2. `apps/core/migrations/tenant_template/` — allocate + register

Request: **tenant_template `000144`** (integration head is `000143`,
per `docs/finance-os/migrations.json` `highest_allocated` —
`m20261003_000143_create_finance_controls`; the lane prompt's `000134`
hint was stale).
Migration package
`docs/finance-os/proposals/X05/migrations/m20261003_0000ALLOCATE_create_finance_extensions.{rs,sql}`
— rename `0000ALLOCATE` → the allocated revision, register the `mod` +
`Box::new(...)` lines next to the `m20261003_000143` entries in
`apps/core/migrations/tenant_template/src/lib.rs`. The `.sql` is
byte-identical to
`apps/core/src/finance/extensions/migrations/tenant.sql`
(`include_str!`ed as `finance::extensions::ddl::TENANT_DDL`; verified with
`cmp`).

DDL is idempotent (`CREATE TABLE IF NOT EXISTS`, `CREATE OR REPLACE
FUNCTION`, `DROP TRIGGER IF EXISTS` + `CREATE TRIGGER`,
`CREATE INDEX IF NOT EXISTS`); VARCHAR+CHECK vocabulary — no new enum
types, no DO-block enums needed, no `CREATE INDEX CONCURRENTLY`. One
partial unique index (`extension_packs_one_active`) enforces the
single-ACTIVATED-version invariant. Guard functions follow the
C05/P10/X01 conventions: `row_version` +1 CAS + frozen identity columns
on `extension_packs`; `extension_pack_config_rows` freezes every column
except the three reviewer-stamp columns (`reviewed_by`,
`reviewed_version`, `reviewed_at`) and is append-only on DELETE;
`extension_activations` is strictly append-only (no UPDATE, no DELETE).

## 3. `tests-container/tests/schema_diff.rs` — fold-ins (if the suite diffs)

Three new tenant tables — `extension_packs`,
`extension_pack_config_rows`, `extension_activations` — plus their
indexes/triggers. If schema_diff asserts on a table allow-list rather
than the frozen golden set, add the three names; the tables are additive
and change no existing column, index, or trigger.

## 4. Router/command wiring — none required

No new command types outside the five `extensions.*` strings declared in
`types::command`. Every mutation runs through
`finance::commands::uow::execute` + `policy:manage`; every read runs
through `audit:read`. Nothing to add to `ledger/command.rs` or the root
router — the lane's service functions are the integration surface.

## 5. Capability advertisement consumption (later lanes, FYI only)

`service::list_capabilities(registry, ctx, env)` /
`capability_for(registry, ctx, key, env)` are the honest advertisement
queries: they return ACTIVATED + compatibility-passing pack capabilities
filtered by activation scope (PRODUCTION covers SANDBOX queries; SANDBOX
never advertises into PRODUCTION). Lanes that dispatch on pack
capabilities should resolve through these — the registry never exposes
code; a resolved capability is a data descriptor (effect ceiling,
required scopes, resource limits, accounting adapters).

## 6. `docs/finance-os/migrations.json`, `TASKS.md`, `progress.json`

Controller-owned bookkeeping — X05 (extension-manifest) marks complete
once registration lands.
