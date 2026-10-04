# X02 — Evidence

Lane: `devin/x02-treasury` off `finance-os/integration` @ `2486f2e`.
Engine: testcontainers postgres (the harness default image in
`tests-container/tests/common/mod.rs`); `docker info` OK at run time —
`ServerVersion 29.7.2`.

## Commands run (CARGO_INCREMENTAL=0 throughout, one cargo process at a time)

```bash
cd apps/core
cargo fmt --check                                              # clean — zero diffs
CARGO_INCREMENTAL=0 cargo test                                 # default suite
docker info                                                    # container gate → 29.7.2
CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml
CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings
CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings
```

## Results

| Suite | Executed | Failed | Skipped |
|---|---|---|---|
| `cargo test` (lib + tests/* + doc-tests) | 196 | 0 | 0 |
| `tests-container` FULL suite (all binaries, real Postgres) | 520 | 0 | 0 |
| `tests-container --test finance_treasury` (X02 suite) | 16 | 0 | 0 |
| `cargo fmt --check` | clean | — | — |
| `clippy --all-targets -D warnings` (lib) | pass | — | — |
| `clippy tests-container --all-targets -D warnings` | pass | — | — |

`cargo fmt --check` reports zero diffs anywhere — no lane files and no
pre-existing drift at run time.

The 520-test full container run includes the 16 X02 proofs; the
`finance_treasury` binary was additionally re-run standalone after a
clippy lint fix (assert syntax only — `assert_eq!(x, bool)` →
`assert!`) and stays 16/16.

## X02 real-DB proofs (16 tests)

| Test | Proves |
|---|---|
| `x02_capability_gates_hold` | `policy:manage`/`report:export`/`payment:prepare`/`audit:read` gates deny the wrong principal; a no-scope principal gets DENIED on every command |
| `x02_replay_same_key_returns_same_receipt` | Same idempotency key replays the stored receipt verbatim — no re-execution |
| `x02_expected_cash_never_counts_as_available` | Cash positions split `confirmed`/`scheduled`/`expected`; `available` excludes every in-flight state; `expected_cash_is_not_available_funds` disclosure present |
| `x02_available_never_leaks_scheduled_or_expected` | Confirmed booked journal balance only — scheduled + expected flows never raise `available` |
| `x02_forecast_manifest_carries_cutoff_and_assumptions` | Manifest carries cutoff (accounting + snapshot + read_at), per-source watermark/state/stale verdicts, assumption register, fx provenance, `DETERMINISTIC_INPUTS` confidence basis; no stale when sources within `max_age` |
| `x02_stale_source_forecast_disclosed` | A January `source_as_of` watermark is disclosed stale by the June cutoff — `stale_sources=true`, exactly `treasury_assumptions` flagged |
| `x02_forecast_fold_exact_per_source` | Per-source fold math: journal confirmed + AR expected-in + AP expected-out + approved intents + assumptions land in the right week buckets with exact Monetary_String values |
| `x02_deterministic_projection_reproduces_from_manifest` | `projection::replay_projection(manifest)` re-derives the identical projection digest from the persisted manifest — fully deterministic, no model state |
| `x02_fx_folds_with_stored_rate_provenance` | EUR flows fold to functional at the stored rate with `rate_version_id` in the manifest fx provenance |
| `x02_unconverted_currency_disclosed_never_silent` | A currency with no resolvable rate is EXCLUDED from totals and disclosed in `unconverted_currencies` — never silently dropped or folded |
| `x02_scenario_evaluation_separate_and_labeled` | Scenario model evaluated separately, persisted in `treasury_scenario_evaluations`, `calibrated=false`, `UNCERTAINTY_ESTIMATE_NOT_A_GUARANTEE` disclosure — never blended into the deterministic run |
| `x02_suggestion_apply_creates_c05_intent_requiring_approval` | `suggestions.apply` produces a real `payment_intents` row via C05 `intents::prepare` + an `approvals` row in `REQUESTED` — treasury never moves money itself |
| `x02_apply_requires_declared_funding_account` | Apply without a declared cash mapping on the funding account is FORBIDDEN |
| `x02_apply_denies_when_confirmed_cover_short` | Cover check at the intent's value date: confirmed + scheduled-in < intent amount → DENIED — expected receipts never cover |
| `x02_cover_includes_prior_scheduled_commitments` | Cover subtracts already-approved scheduled outflows — two suggestions can't both spend the same confirmed cash |
| `x02_withdrawn_assumption_never_folds` | WITHDRAWN assumptions stay on the manifest as WITHDRAWN but contribute nothing to expected flows (append-only withdrawal, never an UPDATE) |

## Semantics pinned by the proofs

- **Three distinct states**: `confirmed` = booked ledger/journal balance
  (plus bank-reported where present), `scheduled` = approved-not-yet-paid
  payment intents + debt/tax schedules, `expected` = open AR/AP items +
  explicit assumptions. A spending decision reads `available =
  confirmed.booked − confirmed.restricted`; scheduled and expected never
  enter it.
- **Freshness is vs the accounting cutoff**, not wall-clock read time:
  `stale = (as_of − watermark) > source_max_age_secs`. `source_as_of` on
  an assumption is the declared source-data date; write timestamps
  (`created_at`/`updated_at`/`committed_at`/`posted_at`) watermark the
  other sources.
- **ISO Mon–Sun week buckets**: w0 is the position bucket
  (date ≤ as_of, includes all overdue); w1 = [as_of+1, next Monday+6];
  w≥2 aligned to ISO weeks. 13-week horizon, `DETERMINISTIC_13W` kind,
  one `OPEN_CONFIRMED` line + 6 measures × 13 weeks = 79 persisted lines
  (`OVERDUE_IN` is a w0 overlay emitted in JSON, not persisted —
  `UNIQUE(forecast_run_id, week_index, measure)` CHECK excludes it).
- **No treasury backdoor**: `suggestions.apply` calls
  `settlements::intents::prepare` inside the same command UoW — a NORMAL
  payment intent + approval request. The suggestion table only records
  the bridge state (`intent_id`, `approval_id`, lifecycle); no money
  moves except through C05.
- **No guarantee claims**: `treasury_scenario_evaluations.disclosure` is
  CHECK-constrained to `UNCERTAINTY_ESTIMATE_NOT_A_GUARANTEE` and
  `calibrated` is CHECK-constrained `FALSE` — the schema rejects a row
  that could be read as a calibrated guarantee.
