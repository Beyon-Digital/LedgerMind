//! Canonical tenant DDL for the payables lane — `include_str!`ed so the
//! module self-verifies its own schema in the container suite. The
//! migration package under `docs/finance-os/proposals/C04/migrations/`
//! embeds a byte-identical copy; the controller's registration step
//! binds the allocated id.
//!
//! A `#[path]`-included copy of this file (container tests) resolves the
//! `include_str!` against this file's own directory — the bytes are
//! shared, so DDL drift between proposal and module is impossible.

pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
