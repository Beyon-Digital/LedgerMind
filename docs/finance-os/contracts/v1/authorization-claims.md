# Contract: execution context and authorization claims (v1)

Locked in P01. Normative source: handoff §6.1, §19.1. Implemented by P05.

## ResolvedExecutionContext (server-only)

Carries canonical principal, tenant ID, legal entity ID, selected book scope,
trusted routing target, correlation/causation IDs, authorization revision,
request channel. Domain code cannot construct it from arbitrary strings; the
transport never submits schema names, DSNs, owner IDs, or asserted roles.

Transport authenticates + resolves routing; domain services additionally
enforce resource scope and business authorization (middleware alone is not
sufficient). Workers/MCP resolve constrained contexts through the same policy
boundary.

## Critical-write authorization claims

Catalog and tenant storage are separate databases — revocation cannot be
claimed atomic (ADR-0007). Default for critical writes:

1. Mint a short-lived, single-operation claim against current catalog
   permissions binding principal + entity + action + payload digest + expiry.
2. Record the claim ID in the tenant command receipt.
3. Revocation before claim → denied. An accepted claim authorizes only that
   exact operation under its expiry; revocation afterwards stops unclaimed
   future work, not committed effects.
4. A claim is never a reusable broad bearer scope; recovery contexts cannot
   reconstruct broader authority.
5. Local mode supplies an equivalent scoped local authority; an unavailable
   authority check fails closed for new critical writes.

Rate-limit claim creation; prevent replay for other command identities. A
routing TTL cache is never an authorization cache.
