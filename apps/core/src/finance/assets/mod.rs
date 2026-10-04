//! E03 — assets, prepaids, accruals and gated lease profiles
//! (handoff §14.3, §25 acceptance).
//!
//! One versioned **schedule + occurrence engine** backs every subject
//! kind: an asset's depreciation, a prepaid's amortization, an accrual's
//! recognition, and a lease's adapter-produced charge lines all
//! materialize as `fa_schedule_occurrences` — one live row per
//! `(schedule, book, fiscal period, kind)`, the `asset+book+period+
//! schedule_version` identity the contract demands. A retried command
//! replays its recorded receipt; a fresh command on a posted occurrence is
//! denied — the same period can never repost.
//!
//! Boundaries this lane holds:
//!
//! - **Posted history is immutable.** Assumption changes land as a new
//!   `fa_schedule_versions` row under a bound approval: PENDING
//!   occurrences supersede, POSTED rows are never touched.
//! - **Leases are gated profiles.** `fa_lease_profiles` are born
//!   DISABLED; only a bound approval carrying the specialist-review
//!   fixture digest enables one, and only the implemented `STRAIGHTLINE`
//!   adapter runs. Anything else reports FEATURE_UNAVAILABLE — this lane
//!   never claims a generic amortization is every lease standard.
//! - **Money is exact.** All amounts are Monetary_String /
//!   NUMERIC(28,4), rendered only through `render::format_money`; the
//!   last charge line takes the exact residual so totals reconcile.
//! - **Posting is the P07 contract.** Journals project into mapped books
//!   through `books::legs` with the documented lock order (period `FOR
//!   SHARE` → profile stamp → sorted account `FOR UPDATE`), MIRROR/REMAP
//!   treatments and bound FX rates; `ADJUST` books are reported
//!   unavailable, not fabricated.
//!
//! This module is wired into `finance::` by the controller — see
//! `docs/finance-os/proposals/E03/registration.md`.

pub mod engine;
pub mod error;
pub mod handlers;
pub mod posting;
pub mod service;
pub mod store;
pub mod types;

/// The tenant-schema DDL — byte-identical to the proposed migration
/// (`docs/finance-os/proposals/E03/migrations/m20261004_0000ALLOCATE_create_finance_assets.sql`).
pub mod ddl {
    /// Tenant DDL applied by the migration.
    pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
}
