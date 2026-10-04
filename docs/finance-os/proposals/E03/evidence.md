# E03 — Evidence

Real-Postgres proofs in
`apps/core/tests-container/tests/finance_schedules.rs` (testcontainers,
`postgres:11-alpine`; the byte-identical `assets::ddl::TENANT_DDL`
proposed as migration `m20261004_0000ALLOCATE_create_finance_assets`).
Commands run through the real `uow::execute` — envelopes, idempotency
keys, `SET LOCAL search_path`, capability gates — and every balance /
provenance / lifecycle assertion reads raw SQL on `fa_assets`,
`fa_deferrals`, `fa_schedules`, `fa_schedule_versions`,
`fa_schedule_occurrences`, `fa_journal_links`, `fa_events`,
`fa_lease_profiles`, `fa_leases`, `book_journals`,
`book_journal_lines`, and `book_effect_sources`.

The fixture boots the full kernel (P04 context + P07 posting + E01 fx +
E02 books + P06 commands + P10 workflow) and layers the assets DDL on
top; the module's own bytes run via `#[path]`-include, identical to the
post-wiring build.

| Proof | What it shows |
|---|---|
| `schedule_retry_cannot_repost_period` | §14.3 headline: an asset (`1200.0000`, 3-month straight-line, `400.0000`/period) is registered and capitalized; posting the period-1 occurrence posts `DR 6100:400 / CR 1500:400` on the primary book exactly once. Same idempotency key → `Execution::Replay` (receipt verbatim, no re-execution). A NEW key posting the SAME occurrence returns `RETRYABLE_CONFLICT` (the live partial unique `fa_occurrences_live` + `PENDING→POSTED` CAS dedupe at row level) — the occurrence stays `POSTED` with `journal_count` unchanged (`2` primary / `1` usd). Unique `asset+book+period+schedule_version` identity makes the retry a no-op. |
| `whole_schedule_replay_idempotent` | `post_due` sweeps all PENDING occurrences ≤ through-date in one transaction: 4 occurrences posted (2 periods × 2 books), one journal per book per period, `journal_count` = 3 per book (acquisition + 2 deps), schedule closes `COMPLETE` when the tail drains, `posted_total` = `1200.0000`. Re-running the sweep with a fresh key posts `0` — the whole-schedule replay is idempotent at row level. |
| `changed_assumptions_preserve_posted_history` | Revise under a bound approval: v1 stays append-only (posted periods 1–3 keep `POSTED` + their v1 journals untouched — journal lines `400.0000` still decode), the unposted tail (4–7) flips `SUPERSEDED`, and a NEW `fa_schedule_versions` row (v2, `200.0000`/period) materializes a fresh grid. Posting the next period lands `200.0000` under v2; `posted_total` = `600.0000` (v1 400 + v2 200). Revising without an approval is denied. |
| `disposal_links_reversal_correctly` | Disposal (cost `1200`, NBV `800` after one posted period, proceeds `500`) posts `DR 1500:400` (acc-dep release) + `DR 1010:500` + `DR 6510:300` loss / `CR 1300:1200` in one journal; asset → `DISPOSED`, schedule → `TERMINATED`, unposted tail → `SUPERSEDED`, and the `fa_journal_links` row of kind `DISPOSAL` carries `reverses_journal_id` = the acquisition journal — the unwind binds the exact acquisition by link, not by convention. |
| `accrual_settlement_and_prepaid_completion` | Accrual (`900`, 3 periods): two posted charges, then a bound settle posts the `REVERSAL` occurrence (already `POSTED`) releasing the remaining `300` to the contra account; posted charges flip `REVERSED` (journals immutable — the unwind is expressed by the reversal occurrence + `SETTLEMENT` links), the unposted tail supersedes, the deferral → `SETTLED` with `settlement_journal_id` recorded. Prepaid (`800`, 2 periods) sweeps to `COMPLETE` with `posted_total` = `800.0000`. |
| `impairment_posts_approved_adjustment` | A bound impairment (`150.0000`) posts `DR 6500:150 / CR 1500:150` as a new `IMPAIRMENT`-linked journal on each mapped book without touching posted history; `asset.impair` without the approval is denied (`APPROVAL_REQUIRED`). |
| `unreviewed_lease_profile_reports_disabled` | A DISABLED lease profile denies activation `FEATURE_UNAVAILABLE` — no generic-amortization fallback anywhere. Enabling requires a bound approval; with it the profile flips `ACTIVE` (a second bound approval replaying the consume path is denied `APPROVAL_STALE` — approvals consume exactly once). An enabled profile still refuses activation when its adapter is unimplemented (`feature_unavailable(lease_adapter_unimplemented)`) — gating is per-adapter, never a universal compliance claim. |
| `capability_and_scope_denied` | A `DATA_ENTRY` principal (no `journal:post`) is denied `FORBIDDEN`. A **second tenant's** context cannot even resolve this tenant's occurrence — `post_occurrence` fails and the home occurrence stays `PENDING` with zero journals (fail-closed isolation proven cross-tenant, not by trusting the filter). An unbounded method (`DECLINING_BALANCE`) is denied `FEATURE_UNAVAILABLE` — methods are gated vocab, never approximated. |

## Gate results (this box, `~/repos/LedgerMind`)

| Gate | Command | Result |
|---|---|---|
| Lib suite | `cd apps/core && CARGO_INCREMENTAL=0 cargo test` | **196 passed / 0 failed / 0 ignored** (126 lib + 25 context-values + 7 document-math + 27 match-math + 5 properties + 1 shim + 2 golden + 3 workspaces + 0 doctests) |
| Container suite | `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml` | **493 passed / 0 failed / 0 ignored** across all suites incl. `finance_schedules` 8/8 — real Docker postgres, zero skipped DB proofs |
| Clippy (core) | `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings` | clean (0 warnings) |
| Clippy (container) | `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | clean (0 warnings) — compiles the identical `assets/` bytes through the `#[path]` shim |
| Format | `cargo fmt --check` (apps/core) + `rustfmt --check` on `src/finance/assets/*.rs` + `tests-container/tests/finance_schedules.rs` | clean |
| Docker | `docker info` server `29.7.2`; image `postgres:11-alpine` pulled — every schedule test runs against real Postgres | ✓ |

Notes:

- `cargo fmt --check` **inside `tests-container/`** reports pre-existing
  drift in `finance_agent_grounding.rs` (A01 lane, commit `76e39c3` —
  untouched by this lane; outside `finance_schedules*`). All E03 files
  are fmt-clean per the per-file checks above.
- One cargo process at a time; `CARGO_INCREMENTAL=0` everywhere; the
  shared repo-root `target/` untouched.
- No `|| true`, no regenerated goldens, no deleted assertions, no
  sleeps, no mutation of posted periods anywhere in the suite.
