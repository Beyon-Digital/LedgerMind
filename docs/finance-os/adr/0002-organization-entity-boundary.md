# ADR-0002: Organization is not a tenant-merge operation

- Status: LOCKED (P01, 2026-10-02)
- Source: handoff §2 ADR-02, §5.

## Decision

Initial invariant: **one existing financial tenant maps to exactly one legal
entity**. An organization groups legal entities; each entity keeps its own
financial tenant and existing schema/silo route. A book belongs to one legal
entity. Branches/locations/cost centers live inside the entity.

Organization metadata and memberships live in the global catalog; entity
financial records live in the tenant data plane. Organization membership does
NOT automatically grant access to member entities. Group reporting receives
explicit authorized entity sets and never silently expands them.

Local mode keeps one auto-provisioned organization/entity/primary book;
offline/local operation is never removed. Multi-entity local support stays
disabled until its own routing + migration proof exists.

## Consequences

- Adding `organization_id` must never change the result of an existing
  tenant-scoped read.
- Never place several legal entities in a legacy tenant schema — that needs a
  separate authorization and a full read/write-path migration review.
- Multi-company provisioning removes the old one-owner restriction only
  through a reviewed forward catalog migration plus a new explicit command
  (P03/P11), never a SQL shortcut or index drop.
