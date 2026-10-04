//! Canonical per-tenant DDL for the commercial document kernel. The
//! registered migration lives at
//! `apps/core/migrations/tenant_template/src/m2026MMDD_000123_create_commercial_documents_v2.rs`
//! (allocated `000123` via `docs/finance-os/proposals/C02/`); the test
//! harnesses `include_str!` this same file — the two stay byte-identical.

/// The tenant-schema DDL: document series + counters, headers, lines,
/// line taxes, schedules, credits, payments, fulfillments.
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
