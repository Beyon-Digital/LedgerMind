//! Finance OS authorization kernel — work package P05.
//!
//! Three pieces, mapped to handoff §5.5/§6.1/§8.1/§19.1 and
//! `contracts/v1/authorization-claims.md`:
//!
//! 1. [`resolve`] — ONE resolve path producing server-only
//!    [`ResolvedExecutionContext`] values from catalog state (tenant →
//!    entity → book → membership). Never from client-supplied identifiers;
//!    wrong references fail before any tenant connection is opened.
//! 2. [`claims`] — short-lived, single-operation authorization claims
//!    binding (principal, entity, book, action, payload_digest, expiry) and
//!    pinning `entity_memberships.authorization_version`. Revocation
//!    linearizes on the membership row lock — the catalog-side
//!    linearization point, no cross-DB transaction (see claims.rs docs).
//! 3. [`adapters`] — thin per-entrypoint adapters for REST / GraphQL /
//!    local / MCP / worker (+ recovery re-resolution). All go through
//!    `resolve_context`; none can widen authority.
//!
//! Wiring: the controller adds `pub mod authorization;` to
//! `apps/core/src/finance/mod.rs` (see
//! `docs/finance-os/proposals/P05/registration.md`).

pub mod adapters;
pub mod claims;
pub mod ddl;
pub mod error;
pub mod resolve;
pub mod roles;
pub mod system;
pub mod types;

pub use adapters::{
    resolve_api_key, resolve_graphql, resolve_local, resolve_mcp, resolve_recovery, resolve_rest,
    resolve_worker, RequestSelection,
};
pub use claims::{
    accept_claim, accept_claim_in_tx, get_claim, mint_claim, ClaimBinding, CLAIM_TTL_SECS,
    MAX_OUTSTANDING_CLAIMS,
};
pub use error::AuthorizationError;
pub use resolve::{open_routing_target, resolve_context, verify_execution_binding, Selection};
pub use roles::capability;
pub use types::{
    binding_matches, AuthorizationClaim, ClaimState, Principal, RequestChannel,
    ResolvedExecutionContext, ResolvedRoute,
};
