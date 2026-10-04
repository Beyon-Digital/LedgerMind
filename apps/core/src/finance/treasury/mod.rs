//! X02 — Treasury and clearly separated cash forecasting.
//!
//! The lane holds four strict separations (handoff §15.3):
//!
//! 1. **States** — CONFIRMED / SCHEDULED / EXPECTED / HYPOTHETICAL are
//!    distinct. Confirmed cash = declared cash-account ledger balances
//!    minus declared restricted; scheduled = approved C05 intents not yet
//!    released; expected = open items + registered assumptions +
//!    intercompany plans; hypothetical = scenario evaluations only.
//!    Expected cash is NEVER available funds.
//! 2. **Projection vs. uncertainty** — the 13-week projection is a pure
//!    deterministic fold over recorded inputs; scenario/statistical
//!    uncertainty is a separate model evaluated and stored separately,
//!    labeled `UNCERTAINTY_ESTIMATE_NOT_A_GUARANTEE` and never blended
//!    into the projection.
//! 3. **Forecast answer vs. manifest** — every forecast carries its
//!    manifest: accounting cutoff + snapshot vector, per-source
//!    watermarks with stale disclosure, registered assumptions, fx
//!    provenance, unconverted currencies, beyond-horizon disclosure, and
//!    the confidence basis (`DETERMINISTIC_INPUTS`, `guarantee: NONE`).
//! 4. **Suggestion vs. movement** — treasury never moves money. A
//!    suggestion applies through a confirmed-cover check into the
//!    ordinary C05 `payments.prepare` path in the same transaction; the
//!    intent still requires `payment:approve` (quorum + SoD) before any
//!    release.
//!
//! Commands ride `commands::uow` envelopes like every sibling lane;
//! reads gate on `audit:read` through the tenant routing target.

pub mod ddl;
pub mod digest;
pub mod error;
pub mod position;
pub mod projection;
pub mod rows;
pub mod rowutil;
pub mod scenario;
pub mod service;
pub mod sources;
pub mod suggest;
pub mod types;

pub use service::*;
pub use types::{
    command, ApplySpec, AssumptionSpec, CashAccountSpec, ForecastSpec, ScenarioModel,
    ScenarioOutflow, ScenarioSpec, SuggestionSpec, WithdrawSpec,
};
