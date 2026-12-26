//! GL account-master write surface (HC10-D public-surface gap closure).
//!
//! `core.accounts.upsert` — the canonical chart-of-accounts write that
//! replaces `POST /api/v1/accounts` (the
//! `accounting::service::upsert_account` → `ACCOUNT_UPSERT` →
//! `ledger::projections::apply_account_upsert` lane, retired under
//! RM-02). Semantics are ported one-for-one — insert-or-update by
//! `account_number`, the same validation, the same update rules — but
//! the write now runs as a `commands::uow` command (envelope, receipt,
//! audit — one transaction), never through the retained `events`
//! stream. Master data only: the op never writes `current_balance`; a
//! new row takes the column `DEFAULT 0.0000` (the same value the legacy
//! projector wrote explicitly) and the HC11-A balance freeze owns every
//! balance write from here.

pub mod chart_plan;
pub mod error;
pub mod import;
pub mod service;
pub mod types;
