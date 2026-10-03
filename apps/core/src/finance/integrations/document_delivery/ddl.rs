//! Canonical per-tenant DDL for the document-delivery lane. The
//! registered migration is proposed under
//! `docs/finance-os/proposals/C07/migrations/` (id allocation via the
//! controller); test harnesses `include_str!` this same file — the two
//! stay byte-identical.

/// The tenant-schema DDL: render artifacts + delivery intents +
/// per-attempt evidence, with append-only/transition guards.
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
