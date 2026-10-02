# K02 — Evidence: bounded reconciliation candidate/match engine

Worker lane: `reconciliation` (`matching-engine`). Branch:
`devin/k02-match-engine` off `finance-os/integration`.
Every gate run on this box with `CARGO_INCREMENTAL=0`, one cargo process at
a time, shared repo-root `target/` untouched. Docker present, so the
container suite executed for real (PostgreSQL 16 via
`testcontainers_modules::postgres::Postgres::default()`).

## Gates — all green, zero skipped

| Gate | Command (cwd `apps/core`) | Result |
|---|---|---|
| Default suite | `CARGO_INCREMENTAL=0 cargo test` | **187 executed / 0 failed / 0 ignored** across 8 test binaries |
| Container suite | `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml` | **188 executed / 0 failed / 0 ignored** across 27 test binaries |
| Clippy | `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings` | clean (exit 0) |
| Container clippy | `CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | clean (exit 0) |
| Format | `cargo fmt --check` | clean |

Breakdown of `finance_match_math` inside the default suite: **27 tests —
23 unit + 4 property tests at 256 cases each** (deadline-free
`ProptestConfig::with_cases(256)` per AGENTS.md convention), all passing:

```
running 27 tests
test result: ok. 27 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.27s
```

## Failing-first record

`tests/finance_match_math.rs` was committed to the lane's working tree
before `src/finance/reconciliation/engine/` existed — the suite could not
compile (`#[path]` include of a missing `mod.rs`), satisfying the
failing-tests-first requirement by construction. Implementation then
landed under `engine/` and the full suite went green on first compile-fix
pass (three mechanical fixes: `amount_tolerance` borrow, a `BTreeSet`
method that doesn't exist on stable, a needless-borrow lint).

## Coverage map (dispatch requirements → tests)

- **Sum conservation** — `prop_sum_conservation` (256 cases): every
  generated allocation set satisfies Σ right − Σ left == recorded
  `difference` exactly, |difference| ≤ policy tolerance, each allocation
  within its subject's observed residual, one currency per candidate.
- **Stable candidate ids** — `prop_candidate_id_determinism` (256) +
  `candidate_ids_deterministic_and_order_independent`: same logical input
  in any slice order → identical 64-hex id set and `model_digest`;
  `different_policy_versions_change_candidate_ids` pins policy binding.
- **Rule coverage** — `exact_one_to_one_proposes_and_validates`,
  `one_to_one_within_tolerance_records_explicit_difference` (+0.05
  recorded, never plugged), `partial_one_to_one_allocates_min_residual_
  both_sides`, `split_one_to_n_covers_many`, `grouped_n_to_one_covers_
  group`.
- **N:N explicit unsupported** — `many_to_many_returns_typed_unsupported`
  (every outcome `Unsupported{ManyToMany}`, zero candidates),
  `nn_requested_with_supported_rules_is_marked_not_silent`.
- **Unknown candidate id rejection** —
  `unknown_candidate_id_rejected_never_falls_back` (64-hex zeros, 64-hex
  `f`s, arbitrary strings, empty → all `RESOURCE_NOT_FOUND` /
  `unknown_candidate_id` — no candidate-zero or first-candidate path
  exists in `validate_match`).
- **Bounded search** —
  `bounded_search_caps_candidates_regardless_of_ledger_size` (400
  plausible counterparts, window 16, cap 8 → ≤8 emitted,
  `plausible_evaluated ≤ 16`, `truncated` flagged) +
  `prop_bounded_candidate_space` (256).
- **Validation** — `prop_validate_roundtrip` (256): lock set == allocated
  member set; `version_conflict_on_validate` → `VERSION_CONFLICT`;
  `shrunk_residual_is_insufficient` → `INSUFFICIENT_RESIDUAL`;
  `policy_version_must_match_candidate_binding` → `VERSION_CONFLICT`;
  `sign_and_currency_mismatch_never_pair`; `date_window_bounds_
  plausibility`; `duplicate_subject_refs_rejected` (construction-class,
  `code: None`).
- **Versioned tolerances** — `policy_validates_versioned_bounds`:
  negative tolerance, scale > 4, zero window/group/cap/budget, empty rule
  set, empty policy identity — all construction errors.

## Scope hygiene

`git status` on the branch touches only: `apps/core/src/finance/
reconciliation/engine/*`, `apps/core/tests/finance_match_math.rs`,
`docs/finance-os/proposals/K02/*`. No controller-owned path modified;
no migrations (registration.md §2 says none — engine is pure).
