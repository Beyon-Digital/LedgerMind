# HC08 — shared-surface patches

`finance-os-hard-cutover/hc08-migration` keeps all edits inside the lane paths
(`apps/core/src/finance/migration/`, `apps/core/tests-container/tests/finance_migration.rs`,
`docs/finance-os/hard-cutover/`). The three patches below touch shared surfaces
owned by other lanes and are **required** for HC08 to function end-to-end.
Apply with `git apply` (or `git am`-style cherry-pick of the diff) on top of the
lane branch, or ask the HC08 lane to fold them in.

## `hc08-authority-registry.patch` — REQUIRED for every new command

`apps/core/src/finance/commands/authority.rs` (`POLICIES` registry, LM-PAR-02):
any operation string absent from `POLICIES` fails closed with
`unmapped_operation` inside `uow::execute` before the handler runs. HC08 adds
eight command surfaces and registers all of them as `p(&[], false, &[])` —
no capability gate at the authority layer, consistent with the existing
`migration.*` entries. The operator gate itself lives in the service layer
(`service::require_operator` → `ctx.has_scope("migration:operate")`), which is
where the other migration commands already keep their own checks.

Newly mapped operations: `migration.backup`, `migration.rehearse_restore`,
`migration.preflight`, `migration.quiesce`, `migration.external_scan`,
`migration.approve`, `migration.postcheck`, `migration.status`.

`migration.approve` and `migration.activate` carry `approval_id` on the
envelope but stay `approval_bound = false`: the workflow-approval artifact is
verified in-handler (`approve::verify_binding` /
`activate::verify_binding` against `approve_intent_digest` /
`activation_intent_digest`), matching the existing `migration.activate`
convention. `verify_bound_approval` returns early for non-approval-bound ops —
the `approval_id` there is provenance, not the grant.

## `hc08-tenant-template-sync.patch` — REQUIRED for production install

`migrations/tenant_template/src/m20261002_000121_create_migration_tables.sql`
is contractually **byte-identical** to
`apps/core/src/finance/migration/migrations/tenant.sql` (see the migration's
header comment). HC08 extends the canonical DDL with the operator plane —
`migration_fences`, `migration_quiesced_work`, `migration_preflight_reports`,
`migration_recovery_sets`, `migration_approvals`, `migration_external_reports`,
`migration_postcheck_reports`, plus the `migration_write_fence` /
`migration_job_fence` trigger functions and their triggers — so the twin copy
must be regenerated (copy `tenant.sql` over it verbatim).

Without this, freshly provisioned tenant schemas lack the fence tables and the
DB-level write fence never engages outside tests.

## `hc08-schema-diff-tables.patch` — REQUIRED for CI green

`tests-container/tests/schema_diff.rs` asserts the tenant-template "extra
tables" set exactly. The seven new `migration_*` tables above must be appended
to the sorted whitelist. Triggers and functions are not introspected by
`canonical_structure`, so no other changes are needed there.

## Notes on non-patches

- `apps/core/src/finance/commands/roles.rs` is intentionally **untouched**:
  `migration:operate` is a granted-scope check, not a capability, so no
  `ALL_CAPABILITIES` entry is needed. Operators receive the scope via
  `membership.granted_scopes`.
- `tasks.json` is the controller's ledger — HC08 does not modify it.
