# P03 registration — org/entity directory + multi-company provisioning

Worker: `identity` lane. Everything below is the exact shared-surface edit set the
controller must apply; the worker itself touched only its allowed paths.

## 1. Module wiring (controller-owned)

`apps/core/src/lib.rs` — add one line alongside the other `pub mod` declarations:

```rust
pub mod finance;
```

`apps/core/src/finance/mod.rs` — new file (trivial; mirrors any other package
root):

```rust
pub mod identity;
```

That is the entire wiring for this lane. The module is self-contained:
`apps/core/src/finance/identity/{mod,types,ids,ddl,directory,mapping,provisioning,seed}.rs`
plus `migrations/{catalog.sql,tenant.sql}` embedded via `include_str!` in `ddl.rs`.

## 2. Migration registration (controller-owned)

Allocate IDs via `docs/finance-os/migrations.json` and rename:

| Fragment | Target registry | Suggested ID |
|---|---|---|
| `proposals/P03/migrations/global_catalog__ALLOCATE___identity_directory.rs` | `migrations/global_catalog/src/` | next ≈ `m20261002_000003_*` |
| `proposals/P03/migrations/tenant_template__ALLOCATE___legal_entity_profile.rs` | `migrations/tenant_template/src/` | next ≈ `m20261002_000114_*` |

Then list each in its registry's `src/lib.rs` `migrations()` vec (module +
`Box::new(...)`), matching the existing `m20260824_000001_*` /
`m20260921_000002_*` style.

Ordering requirement: the catalog revision must run before any tenant template
application that expects `legal_entity_directory`/`entity_memberships` —
standard registry ordering already guarantees this (catalog migrates at
bootstrap, tenant template at provision).

Backfill note: `map_existing_tenant` is the forward migration for pre-P03
tenants. It is a domain command (`identity::mapping::map_existing_tenant`),
NOT a data migration — the controller decides when to run it for each tenant
(see §5.5 "expand → map → verify"). The tenant-template revision is written
`CREATE TABLE IF NOT EXISTS`-safe so it is a no-op on tenants already expanded
by `provisioning::step_schema_expand`.

## 3. API surface (controller decides; nothing required now)

The lane exposes domain services only — no route handlers were written, per
scope. When the API adapter lands, the natural bindings are:

| Domain function | Suggested route shape |
|---|---|
| `provisioning::provision_company(registry, requester, issuer, key, req)` | `POST /api/v1/organizations/companies` (idempotency key header) |
| `provisioning::create_organization(...)` | `POST /api/v1/organizations` |
| `provisioning::resume_operation(registry, requester, op_id)` | `POST /api/v1/provisioning-operations/{id}/resume` |
| `provisioning::operation(...)` | `GET /api/v1/provisioning-operations/{id}` |
| `directory::*` reads (`organization`, `entities_for_user`, `entities_in_organization`, `memberships_for_entity`, `service_principal`) | corresponding GETs |
| `directory::{add_organization_member, grant_entity_membership, end_entity_membership, register_service_principal, revoke_service_principal, archive_organization}` | corresponding writes |
| `mapping::map_existing_tenant` | admin/repair-only: `POST /api/v1/admin/tenants/{id}/map-entity` |

AuthN: these functions take `requester`/`issuer` as parameters — the adapter
derives them from the JWT exactly as `workspaces::provision` already does; no
`AppState` fields are needed beyond the existing `DbRegistry`.

## 4. Dependencies

None. Everything compiles against existing `Cargo.toml` deps (`sea-orm`,
`uuid`, `sha2`, `serde_json`, `chrono`, `thiserror`).

## 5. `tenant_assignments` / one-owner compatibility

- The catalog migration drops `idx_tenants_provisioning_owner` (partial unique
  index that enforced one-tenant-per-owner). `provision_company` writes
  `tenants` rows with `provisioning_owner = NULL` and
  `provisioning_key = tenant_id`; idempotency authority moves to
  `provisioning_operations UNIQUE (requester_identity, operation,
  idempotency_key)`.
- `workspaces::provision` is untouched: it still enforces its in-code
  assignment check, so the legacy path keeps working for single-company users
  during the transition.
- `entity_memberships.tenant_assignment_id` links each mapped/compat grant to
  the `tenant_assignments` row that backs the existing routing claim —
  `resolve_target` and tenant-scoped auth need zero changes.
