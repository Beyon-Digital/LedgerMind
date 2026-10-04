//! Settlement corrections lane — C06. Corrections, credits, refunds and
//! reversals are appended facts: new typed events and registry rows
//! linked to the original — never an update to a posted allocation or a
//! money event.
//!
//! Commands (`types::command`):
//!
//! * `corrections.credit.apply` — apply a credit note / debit note
//!   settlement's residual to open items through the lane's own locked
//!   `allocations::apply` (§11.3). No journal — the note posted at issue.
//! * `corrections.refund.apply` — refund an original money event:
//!   unapplied residual first, explicit `clawback_allocations` reversals
//!   free the rest inside the same `uow` transaction; the linked money
//!   event (AR `REFUND`/`CHARGEBACK` out, AP vendor `REFUND` in) is
//!   append-only. Provider events dedupe on the claim identity.
//! * `corrections.payment.reverse` — reopen every applied balance via
//!   `allocations::reverse`, mirror the residual back to funding, close
//!   record + settlement `REVERSED`. Bookkeeping only — never a bank
//!   cancellation claim.
//! * `corrections.payment.correct` — reversal + re-record under one
//!   idempotency identity; moved amounts land explicit (re-apply or
//!   unapplied residual) so nothing strands.
//! * `corrections.credit.unwind` — after a note voids, reverse its
//!   consumed allocations and close the settlement `REVERSED`.

pub mod ddl;
pub mod engine;
pub mod rows;
pub mod service;
pub mod types;
