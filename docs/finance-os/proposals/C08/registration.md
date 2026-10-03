# C08 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; the lane itself only
wrote `apps/core/src/finance/reporting/sme/*`,
`apps/core/tests-container/tests/finance_sme_reports.rs`, and this
proposals tree. The module compiles standalone today via the
`#[path]`-include shim inside the container suite — every source
references `crate::finance::reporting::sme::*`, which the shim maps to
the on-disk subtree, so it resolves identically under the real crate
tree after wiring.

## 1. `apps/core/src/finance/reporting/mod.rs` — NEW FILE

```rust
//! Finance OS reporting lanes — read-side projections over the
//! append-only event truth (never mutable header state).

pub mod sme;
```

(`finance/reporting/` is new: the lane may only write inside `sme/`,
so the parent `mod.rs` is controller-owned. Two lines of content —
the doc comment may be any text.)

## 2. `apps/core/src/finance/mod.rs`

Insert one line into the existing module list (alphabetically after
`pub mod reconciliation;`, before `pub mod settlements;`):

```rust
pub mod reporting;
```

That is the entire wiring surface: `finance/reporting/sme/mod.rs`
already declares its own `pub mod` children (`aging error fold money
rows rowutil service snapshot statements tieout types`) and the public
re-exports (`SmeReportError`, the six report fns, all report/spec
types). No router, command-dispatch, projections, or api-client changes
are needed — reports are pure read calls, invoked as
`finance::reporting::sme::ar_aging(&registry, &ctx, spec)`.

## 3. Migrations — none requested

The lane reads only merged lane tables (`ar_/ap_open_items`,
`ar_/ap_allocation_events`, `ar_/ap_settlement_sources`,
`payment_records`, `settlement_corrections`, `book_journals`,
`book_journal_lines`, `commercial_headers_v2`, `chart_of_accounts`,
`account_role_mappings`). It introduces no tables, no checkpoint/cache
table (the bounded-read folds are single grouped queries; a snapshot
accelerator is X03's lane if ever wanted), and no capability
vocabulary — reports ride the existing `party:read` capability.
Next free ids stay untouched (tenant_template `000132`,
global_catalog `000005`).

## Public surface the wiring exposes

| Entry fn | Report |
|---|---|
| `ar_aging` / `ap_aging` | Cutoff-aware aging `AS OF` an explicit `as_of` date: keyset-paged open items with per-currency bucket totals, residuals folded from `*_allocation_events` inside the cutoff. |
| `customer_statement` / `vendor_statement` | Per-party date-range statement: opening balance, chronological DOCUMENT_ISSUED / SETTLEMENT_DECLARED / ALLOCATION_APPLIED / ALLOCATION_REVERSED / SETTLEMENT_CONSUMED / VOID lines, closing balance — `opening + Σ lines = closing`. |
| `control_tie_out` | AR/AP control in `book_journal_lines` vs subledger residuals + held settlements: both totals, the difference, per-currency rows, snapshot metadata. |
| `money_snapshot` | Home money projection: cash position, AR/AP outstanding, overdue splits — every figure carries its source metadata; unmapped `AccountRole` = `TypedGap`, never a guessed account. |

Every entry point takes `&Registry` + `&ResolvedExecutionContext` +
spec, gates on `capability::PARTY_READ`, pins one
`REPEATABLE READ, READ ONLY` tx, and returns
`serde_json::Value` (serde-free contract for the container suite).
