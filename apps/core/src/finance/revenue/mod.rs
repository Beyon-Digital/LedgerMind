//! E04 — Revenue contracts and bounded revenue-recognition profiles
//! (handoff §14.4, §25 E04).
//!
//! Model: a **contract** carries versioned accounting terms —
//! transaction price, obligations (deliverable units) with allocation
//! shares, the reviewed recognition profile, and the three posting
//! accounts — plus two explicit schedules: `rev_billing_events` (what
//! gets billed when) and `rev_recognition_occurrences` (what gets
//! recognized when). Billing and recognition are *independent events*:
//! executing a billing event posts `DR billing / CR deferral` and never
//! recognizes; executing an occurrence posts `DR deferral / CR revenue`
//! and never bills. The contract head's `billed_total` /
//! `recognized_total` counters are the position — `billed − recognized`
//! is the deferral (contract liability; a debit balance is an unbilled
//! contract asset), and `recognized + deferred + unbilled ==
//! transaction_price` at every point.
//!
//! The first compiled-in recognition profile is explicitly bounded:
//! `STRAIGHT_LINE_MONTHLY` — day-prorated monthly occurrences over each
//! obligation's fixed service window. Usage/milestone/variable
//! consideration profiles have no implementation here; naming one fails
//! with `FEATURE_UNAVAILABLE`. Policies are code — selected by
//! authorized actors (`policy:manage`), never inferred from prose.
//!
//! Modifications never edit a version: `contract.modify` supersedes the
//! current version and writes the next under a selected reviewed
//! adjustment policy — `PROSPECTIVE` spreads the unrecognized remainder
//! forward; `CUMULATIVE_CATCHUP` additionally materializes one
//! contract-level CATCHUP occurrence for the recomputed delta (negative
//! catch-up is refused — reversals are out of the first profile's
//! bounds).
//!
//! Every journal reaches the ledger through a synthetic `journal.post`
//! invocation run by the P07 bridge (legs.rs), under the documented
//! lock order (period guard → contract head → schedule row → posting
//! internals). Occurrence execution is idempotent at two levels: the
//! command receipt replays the same-key retry, and the row's terminal
//! status dedupes a different-key repeat — an occurrence can never be
//! recognized twice.

pub mod billing;
pub mod contracts;
pub mod ddl;
pub mod digest;
pub mod error;
pub mod jobs;
pub mod legs;
pub mod recognition;
pub mod rows;
pub mod rowutil;
pub mod schedule;
pub mod service;
pub mod types;

pub use error::RevenueError;
pub use types::*;
