//! O01 — Employee expense approval and reimbursement (handoff §13.1).
//!
//! The expenses lane owns the claim aggregate that turns an employee
//! expense report into exactly one reimbursable payable per approved
//! claim — plus the corporate-card clearing for company-paid lines:
//!
//! - `claims` — report/lines/receipts lifecycle: register → submit →
//!   decide → post → (void | reimburse-sync), mirroring `payables::bills`.
//!   Submit builds the would-be BILL draft(s) through C02, evaluates the
//!   named P10 policy set, and binds the post intent into a P10 approval.
//!   Post verifies the binding and issues the draft(s); the controller's
//!   issue hook materializes the `ap_open_items` payable(s) atomically.
//! - `clearing` — the corporate-card clearing record: card-paid lines
//!   issue a second BILL to the card-program party (never the employee);
//!   the clearing converges when that card payable settles.
//! - `policy` — the lane's approved rate configuration: versioned,
//!   effective-dated profiles carrying mileage/per-diem rates. Rates are
//!   configuration rows activated under `policy:manage` — never
//!   model-generated constants.
//! - `service` — the command surface: every write is a typed command
//!   through `commands::uow` (receipt + effects + audit in one tenant
//!   transaction). No reads mutate; no command posts a journal outside
//!   the declared `posting` scope.
//!
//! Capability mapping (the fixed §8.1 vocabulary — the lane reuses the
//! bill/payment tokens; contract-impact records the rationale):
//! - register / submit / cancel / resolve_duplicate → `bill:draft`
//! - decide → `bill:approve` (approver spec carries
//!   `requester_neq_approver` — submitter ≠ approver)
//! - post → `bill:post`
//! - void → `journal:adjust` (it posts mirrored reversal journals)
//! - sync / card clear → `payment:reconcile` (allocation convergence)
//! - policy profile upsert / activate → `policy:manage`
//! - reads → `party:read`

pub mod claims;
pub mod clearing;
pub mod ddl;
pub mod digest;
pub mod error;
pub mod policy;
pub mod rows;
pub mod rowutil;
pub mod service;
pub mod types;

pub use error::ExpenseError;
