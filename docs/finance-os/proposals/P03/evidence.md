# P03 evidence — org/entity directory + multi-company provisioning

Engine: PostgreSQL 17 (testcontainers-rs, `postgres:17-alpine`), Docker
daemon verified live (`docker info` OK — no suite skipped).

## Commands run (all with `CARGO_INCREMENTAL=0`, sequential on shared target)

| Command | Result |
|---|---|
| `cd apps/core && cargo test` | **122 passed / 0 failed** (lib + unit + doc suites) |
| `docker info >/dev/null` | OK |
| `cargo test --manifest-path tests-container/Cargo.toml` | **51 passed / 0 failed / 0 skipped** across 14 test binaries |
| `cargo clippy --all-targets -- -D warnings` | clean |
| `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | clean |

## New tests (12, all Docker-backed, all passing)

`tests-container/tests/finance_identity.rs` (5):
- `legacy_tenant_maps_without_access_expansion` — a legacy
  `workspaces::provision` tenant maps to derived org/entity ids; each
  `tenant_assignments` row becomes an `entity_memberships` row with role +
  scopes preserved verbatim and a `tenant_assignment_id` back-link; org
  membership is granted but confers **no** extra entity access (ADR-0002);
  tenant-local `legal_entity_profile` seeded `migration_state='MAPPED'`.
- `legacy_map_is_idempotent_and_repairable` — re-running the map converges on
  the same ids and rows; a deleted directory row is recreated ACTIVE on
  repair.
- `directory_reads_are_entity_confined` — grant/end membership lifecycle;
  non-admin writes → `FORBIDDEN`; ended membership revokes the compat
  `tenant_assignments` row.
- `service_principal_lifecycle` — register (opaque credential ref, capability
  tokens, future expiry), entity-scoped listing, revoke ends its membership;
  member principal cannot revoke.
- `organization_archives_only_with_current_version` — stale version →
  `VERSION_CONFLICT`; current version soft-archives.

`tests-container/tests/finance_identity_provisioning.rs` (7):
- `provision_company_reaches_active` — all six recorded steps
  (`CATALOG_RECORDED → SCHEMA_EXPANDED → CONTEXT_SEEDED → MAPPING_VERIFIED →
  MEMBERSHIP_APPLIED → ACTIVATED`); derived `tenant/entity/org` ids asserted;
  catalog directory, tenant `legal_entity_profile`, and compat
  `tenant_assignments` agree.
- `replay_stable_ids_and_multi_company` — replaying the same idempotency key
  returns identical ids; the same key with an altered payload →
  `IDEMPOTENCY_CONFLICT`; a second `provision_company` by the same owner
  succeeds (one-owner restriction retired through the new command);
  legacy `workspaces::provision` for a second company still errors.
- `concurrent_same_key_converges` — 8 concurrent `tokio::spawn` calls with
  one key converge on exactly one operation row and one tenant row.
- `partial_failure_is_inactive_and_repairable` — sabotage harness: tenant
  schema pre-created with a malformed `legal_entity_profile` → operation
  fails at `CONTEXT_SEEDED`, recorded `FAILED` with sanitized
  `failure_code`; tenant stays `PROVISIONING`, entity stays `PROVISIONING`,
  `require_writable_entity` → `RETRYABLE_CONFLICT`. After dropping the bad
  table, `resume_operation` replays the unmarked predecessor step and
  completes `ACTIVE` with the same ids.
- `existing_org_requires_admin_and_scopes_membership` — `Existing` org target
  requires requester org admin (`FORBIDDEN` for stranger and plain member);
  admin run scopes membership to the new entity only.
- `operations_are_requester_scoped` — another identity cannot view/resume
  the operation (`FORBIDDEN` / `RESOURCE_NOT_FOUND`).
- `create_organization_replays_idempotently` — org creation is a recorded
  operation; same-key replay returns the same row.

## Race / replay artifacts

- Serialization: `pg_advisory_xact_lock(hashtextextended(op_id))` for the
  whole drive; concurrent same-key callers wait, then observe committed
  steps (test: `concurrent_same_key_converges`).
- Deterministic ids: SHA-256 namespaced derivation (`operation_id`,
  `provisioned_tenant_id`, `provisioned_entity_id`,
  `provisioned_organization_id`, `legacy_*_id`) — same truncation as the
  existing `workspaces::provisioning_id`.
- Idempotency authority: `provisioning_operations
  UNIQUE (requester_identity, operation, idempotency_key)` +
  `request_digest` mismatch → `IDEMPOTENCY_CONFLICT`.
- Failure semantics per ADR-0007: catalog claim commits first; every
  env-side step records itself in `completed_steps`; failure marks the op
  `FAILED` with `{CLASS}_AT_{STEP}` and unmarks the failed step's
  predecessor so the repair drive replays it; nothing is ever written as if
  atomically committed across databases.

## Known limitations / escalations for the controller

1. **Module wiring required** — `pub mod finance;` in `lib.rs` and
   `apps/core/src/finance/mod.rs` (`pub mod identity;`) are controller-owned
   edits, intentionally absent from this PR. Verification ran with them
   applied locally; the committed tree compiles, but `tests-container`'s
   `finance_identity*` tests reference `core_lib::finance::identity` — apply
   `registration.md` §1 before running them on the merged tree.
2. **`idx_tenants_provisioning_owner` drop** — the legacy one-owner index is
   removed by the proposed catalog migration; `workspaces::provision` still
   self-checks assignments, so the legacy path is unaffected. Controller
   should confirm no other lane depends on the index.
3. **CATALOG DDL ordering** — the catalog revision must precede tenant
   template application; registry order already provides this.
4. `primary_book_id` on `legal_entity_profile` is declared UUID without FK —
   P04 (books/periods) owns the back-reference.
5. `service_principals` memberships grant no `tenant_assignments` row by
   design (principals are entity-confined and use a different claim path);
   P05 authorization must route principal claims accordingly.
6. Tenant-schema expansion for legacy tenants applies `tenant.sql` with
   `IF NOT EXISTS` guards — once the controller registers the tenant
   revision, provisioned tenants get it from the template and the guard is
   a no-op.
