# P03 contract impact

## Summary: additive only, no contract-version bump required

All changes are additive to the catalog schema and to the domain-service
surface. No existing endpoint, GraphQL type, claim shape, or tenant-schema
table is altered.

## Catalog schema (`global_catalog`)

New enums: `organization_lifecycle`, `organization_role`, `entity_status`,
`membership_status`, `provisioning_state`, `principal_status` (created via
`DO $$ … EXCEPTION WHEN duplicate_object` blocks — PostgreSQL has no
`CREATE TYPE IF NOT EXISTS`, so the migration is idempotent under bootstrap
re-run).

New tables: `organizations`, `organization_memberships`,
`legal_entity_directory`, `entity_memberships`, `provisioning_operations`,
`service_principals`. New FKs point into existing `tenants`, `users`,
`tenant_assignments` — never the reverse, so existing rows are untouched.

**One behavioral change on an existing object:**
`DROP INDEX IF EXISTS idx_tenants_provisioning_owner`. The index enforced
one-tenant-per-owner; removing it is the forward-migration half of
multi-company support (the other half is the `provision_company` command that
bypasses `provisioning_owner` entirely). The legacy `workspaces::provision`
path keeps its own in-code assignment check, so behavior for that path is
unchanged. No existing tenant row needs a backfill — `provisioning_owner` and
`provisioning_key` remain populated on rows written by the legacy path.

## Tenant schema (`tenant_template`)

New table: `legal_entity_profile` (singleton row: entity/org identity,
functional currency, timezone, country-pack version, migration state,
`primary_book_id` intentionally FK-free until P04 owns books). Existing
tenant tables untouched. Written `IF NOT EXISTS`-safe: the same DDL is applied
by `step_schema_expand` for pre-registration operation, and becomes a no-op
once the registered tenant migration owns it.

## Claims / routing (`resolve_target`, `tenant_assignments`)

Unchanged. P03 maps the org/entity model onto the existing claim surface
rather than replacing it: every entity membership granted to a user also
writes a `tenant_assignments` row (recorded back-link in
`entity_memberships.tenant_assignment_id`), so `resolve_target`,
`with_tenant_connection`, and the tenant-scoped REST/GraphQL guards behave
exactly as before. Org membership grants **no** tenant assignment — per
ADR-0002 org membership is not entity access.

## Error vocabulary

P03's `IdentityErrorCode` maps 1:1 onto `contracts/v1/error-vocabulary.md`
(`INVALID_REQUEST`→`InvalidRequest`, `FORBIDDEN`, `RESOURCE_NOT_FOUND`,
`VERSION_CONFLICT`, `IDEMPOTENCY_CONFLICT`, `RETRYABLE_CONFLICT`,
`FEATURE_UNAVAILABLE`, `DEPENDENCY_UNAVAILABLE`, `UNAUTHENTICATED` via the
`bind_profile` path). No new vocabulary entries. Provisioning
`failure_code` values are `{CLASS}_AT_{STEP}` — engine-internal, bounded, and
sanitized (SQL text and parameter values are never stored), so they do not
extend the wire vocabulary.

## api-client / TS contract

None — no REST routes are added in this package (controller wires adapters
per `registration.md`). `packages/api-client` is untouched.
