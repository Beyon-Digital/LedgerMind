//! Consolidation (E06) — group/reporting config, explicit source
//! manifests, reviewed eliminations, and a separate consolidation read
//! model that NEVER touches subsidiary ledgers.
//!
//! Layout:
//!   * `types` — contract vocabulary (commands, effects, blocker kinds,
//!     status enums) + row/spec structs,
//!   * `catalog` — the catalog-plane read model that re-proves the
//!     recorded grant and resolves each member's target plane,
//!   * `snapshot` — head-bounded, cutoff-bounded per-source read
//!     transactions (ADR-07: short txs, never a distributed write),
//!   * `build` — deterministic, I/O-free assembly: mapping coverage,
//!     `Money::convert` translation, per-journal rounding residual,
//!     E05-correlation elimination matching,
//!   * `rows` — every cons_* SQL statement (param-typed, no
//!     interpolation of identifiers),
//!   * `service` — the command surface through `uow::execute`,
//!   * `ddl` — `TENANT_DDL` byte-identical to the proposal SQL,
//!   * `error` — `ConsError` in the locked 17-code vocabulary.

pub mod build;
pub mod catalog;
pub mod ddl;
pub mod error;
pub mod rows;
pub mod rowutil;
pub mod service;
pub mod snapshot;
pub mod types;
