# P05 contract impact

## Normative sections exercised

- **§5.5 / §19.1** — claim mint + acceptance implement the "short-lived,
  single-operation authorization claim" default. The linearization point is
  catalog-side only: the `entity_memberships` row lock taken `FOR UPDATE`
  inside the claim transaction. No cross-database atomicity is claimed —
  catalog decides authority, tenant executes; the claim row is the join.
- **§6.1** — `ResolvedExecutionContext` is produced only from catalog
  state; it carries principal/tenant/entity/book/route/correlation/
  causation/authorization-revision/channel per
  `contracts/v1/authorization-claims.md`. Fields are private — domain code
  cannot construct it from arbitrary strings, and the transport never
  supplies schema names, DSNs, owner ids, or roles.
- **§6.4/§6.5** — the claim pins the authorization/operation fence (lock
  order step 1: `authorization/operation fence → command receipt → …`).
  `accept_claim` performs the fence inside the catalog; the tenant command
  transaction runs strictly after acceptance.
- **§8.1** — `roles.rs` maps the catalog `user_role` enum to the fixed
  capability vocabulary, gated by `granted_scopes`. Deny-by-default:
  unknown role ⇒ ∅. This is the initial static mapping; P10's policy
  engine refines conditions (approval depth, SoD, limits) on top.
- **§8.5 error vocabulary** — `AuthorizationError` emits only locked codes:
  `UNAUTHENTICATED`, `FORBIDDEN`, `RESOURCE_NOT_FOUND`,
  `RETRYABLE_CONFLICT`, `DEPENDENCY_UNAVAILABLE` with `reason`/`next_action`
  (same envelope shape as `ContextError`).
- **FIN-001/002/008** — forged tenant/entity/book references cannot change
  routing (resolution is catalog-only; tests drop the pool DB to prove no
  tenant I/O); recovery re-resolves through the claim binding instead of
  re-granting.

## Contracts touched

- `authorization-claims.md` — IMPLEMENTED by `finance::authorization`
  (context + claims + revocation boundary). The claim carries
  `(subject, entity, book, action, payload_digest, expiry,
  authorization_version)`; `bound_command_id` optionally pins the command
  identity at mint; acceptance binds `accepted_command_id` on first use.
- `command-envelope.md` — FUTURE CONSUMER (P06): the receipt records
  `claim_id`; canonicalization produces the `payload_digest` claims bind.
- `approval-binding.md` — UNAFFECTED directly; approval checks run after
  the claim boundary inside the command tx (P07+).
- `error-vocabulary.md` — no new codes introduced.

## Compatibility

- Existing perimeter behavior is unchanged — the module is additive; no
  handler, guard, or routing code is modified. `auth::TenantContext`,
  `PerimeterGuard`, `command_gate`, `local`, `mcp` keep working.
- The v1 paths (`resolve_tenant_context`, `resolve_target`,
  `tenant_assignments`) are not replaced here — adapters coexist; the
  controller chooses cut-over order at integration.
