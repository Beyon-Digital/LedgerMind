# P05 registration — shared-surface needs

Worker lane `security` / resource `authorization-kernel`. This lane touched
ONLY its allowed paths (`apps/core/src/finance/authorization/*`,
`apps/core/tests-container/tests/finance_authorization.rs`,
`docs/finance-os/proposals/P05/*`); the items below are the shared-surface
hooks the controller applies at integration.

## 1. Module wiring (controller-owned)

`apps/core/src/finance/mod.rs` — add one line (alphabetical, before
`context`):

```rust
pub mod authorization;
```

(`pub mod finance;` in `apps/core/src/lib.rs` already exists from the
P03/P04 integrations — no lib.rs change needed.)

Until that line lands, `finance::authorization` is not part of
`core_lib`'s public API. The container suite
(`tests-container/tests/finance_authorization.rs`) `#[path]`-includes the
module's leaf files and declares crate-path shims
(`mod db/auth/identifiers/local/finance` re-exporting `core_lib` items), so
the `crate::` references inside the module resolve to the identical
concrete types the post-wiring build sees — the tested bytes are the same.
`cargo test` stays green pre-wiring; after wiring it exercises the same
sources a second time through `core_lib::finance::authorization`.

> Verification note: the worker compiled the module inside `core_lib` by
> applying this one-line wiring locally (uncommitted). Evidence in
> `evidence.md` covers both the wired `cargo check`/`clippy` run and the
> `#[path]`-driven container suite that runs on the PR branch as committed.

## 2. Catalog migration (controller-owned allocation)

Proposed migration: `docs/finance-os/proposals/P05/migrations/m2026MMDD_0000ALLOCATE_create_authorization_claims.{rs,sql}`
(P04-style `.rs` + `include_str!`'d `.sql` pair — the container suite
executes the same SQL bytes via `authorization::ddl::CATALOG_DDL`).

Controller steps:

1. Allocate the next global-catalog revision id (`migrations.json`
   `next_unallocated` ≈ `000004` at branch time — verify, don't assume).
2. Rename both files to `m<date>_<id>_create_authorization_claims.{rs,sql}`
   under `apps/core/migrations/global_catalog/src/`; update the
   `include_str!` filename to match.
3. Register `mod m<...>;` + the `Migration` impl in
   `global_catalog/src/lib.rs` (controller-owned) and bump
   `docs/finance-os/migrations.json` head + `baseline.json` catalog head.

Creates: enum `global_catalog.authorization_claim_state`
(`ISSUED`,`ACCEPTED`,`EXPIRED`,`REVOKED`), table
`global_catalog.authorization_claims`, and three indexes (entity,
membership, partial outstanding-claims bound index). No tenant-side
migration is proposed — claims live in the catalog where authority lives
(§19.1); the tenant command receipt that references `claim_id` is P06's
table, not this package's.

## 3. API surface — what the entrypoints call

All resolution funnels through one function; adapters are 10-line
translations:

- `finance::authorization::resolve_context(registry, channel, principal, tenant_id, &Selection)`
  — the ONE path: catalog-only, fails closed, never opens a tenant
  connection.
- Adapters (all `async`, all take `&DbRegistry`):
  - `resolve_rest(registry, &TenantContext, &RequestSelection)` — drop-in
    after the existing `api::tenant_context()` extraction; returns
    `AuthorizationError` (`UNAUTHENTICATED`/`FORBIDDEN` map onto the
    perimeter's existing 401/403 envelope).
  - `resolve_graphql(registry, &TenantContext, &RequestSelection)` — after
    `PerimeterContext.tenant_context`; error codes map onto the guard's
    `UNAUTHENTICATED`/`FORBIDDEN` extension codes.
  - `resolve_mcp(registry, &TenantContext, &RequestSelection)` — inside
    `mcp::dispatch`'s context derivation.
  - `resolve_local(registry, tenant_id, &RequestSelection)` — local
    runtime; the fixed `LOCAL_USER_ID` subject must hold a real
    `entity_memberships` row (produced by the P03 provisioning/map path —
    same authority, no local bypass).
  - `resolve_worker(registry, service_principal_id, tenant_id,
    &RequestSelection)` — jobs/reconciler/recovery: service-principal
    identity, re-checked every call.
  - `resolve_recovery(registry, claim_id)` — re-resolves the claim's
    recorded binding through the normal path; FORBIDDEN once authority is
    revoked. Recovery re-checks, never re-grants.
- `claims::mint_claim(registry, &ctx, &ClaimBinding)` — mint the
  single-operation claim bound to (principal, entity, book, action,
  payload_digest, expiry, membership `authorization_version`).
- `claims::accept_claim(registry, claim_id, command_id, action,
  payload_digest)` — the acceptance linearization point; idempotent per
  `(claim, command)` for uncertain-commit recovery.
- `resolve::verify_execution_binding(&tenant_tx, &ctx)` — inside the tenant
  transaction: `legal_entity_profile` mirror + `books` ownership/lifecycle
  check.
- `resolve::open_routing_target(registry, ctx.route())` — produces
  `db::routing::Target` for `with_tenant_connection`; routing stays inside
  `db::routing`'s gate (no session `SET`, no client DSNs).
- `resolve::open_routing_target` is the ONLY connection constructor; the
  route carries catalog facts only (`ResolvedRoute::PoolSchema |
  SiloDsn`).

### Suggested call sites (controller-owned files — adapters are additive)

- `api/mod.rs` after `tenant_context(...)`: for finance commands,
  `resolve_rest(registry, &ctx, &sel)` → `mint_claim` → route through
  `open_routing_target` → inside `with_tenant_connection`,
  `verify_execution_binding` then `accept_claim` — or per §6.4, acceptance
  before the command transaction commits, driven by P06's UoW.
- `graphql` resolvers, `mcp::tools::invoke`, `copilot::command_gate::submit`
  — same shape; `command_gate` adds scope check on the resolved ctx's
  `scopes`/`capabilities`.
- Worker/recovery drivers: `resolve_recovery(registry, claim_id)` →
  compare `claim.action`/`payload_digest`/`accepted_command_id` against the
  stored command; call `accept_claim` again only for the SAME command id
  (idempotent).

## 4. Dependencies

No `Cargo.toml` edits (forbidden). The module uses only deps already in
`apps/core/Cargo.toml`: `sea-orm`, `uuid`, `chrono`, `tokio` — plus
`core_lib` internals (`db`, `auth`, `identifiers`, `local`,
`finance::identity`, `finance::context`). No `serde`/`sha2`/`thiserror`:
claim payloads bind a caller-computed 64-hex digest (canonicalization is
the command envelope's job — P06), so the kernel stays dep-light and the
container suite includes it verbatim (no stand-in needed).

## 5. Compat notes

- **Auth boundary shift**: `auth::TenantContext` stays the perimeter
  authentication output; `ResolvedExecutionContext` is the authorization
  output derived from it — fields private, constructible only via
  `resolve_context`.
- `tenant_assignments` is NOT consulted by `resolve_context` —
  `entity_memberships` is the authority; the compat mirror can only
  preserve, never mint. Entrypoints that still rely on `TenantContext.scopes`
  (e.g. `require_scope`, `PerimeterGuard`) keep working unchanged; the new
  path narrows through membership scopes for finance commands.
- `ResolvedRoute` duplicates `routing::resolve_target`'s catalog read on
  purpose: resolution must not depend on the 30s cached row for authority
  (§19.1 — cached routing metadata cannot grant permission; the claim pins
  the fresh version). `open_routing_target` reuses the same storage shape
  (`Target::Pool`/`Target::Silo`) so `with_tenant_connection` is untouched.
- Local mode needs a catalog membership for `LOCAL_USER_ID` — provided by
  `identity::provision_company`/`map_existing_tenant` after the seed tenant
  is bound; until then `resolve_local` fails closed (FORBIDDEN), which is
  the correct fail-closed behavior rather than a synthesized broad scope.
