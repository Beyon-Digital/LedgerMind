# E01 — Evidence

Real-Postgres proofs in `apps/core/tests-container/tests/finance_fx.rs`
(testcontainers, `postgres:11-alpine`; the byte-identical
`fx::ddl::TENANT_DDL` proposed as migration
`m20261003_0000ALLOCATE_create_finance_fx`). Commands run through the real
`uow::execute` — envelopes, idempotency keys, `SET LOCAL search_path`,
capability gates — and every money assertion reads raw SQL on the
`book_journal_lines` / `fx_*` / settlement tables.

The fixture composes the *wired* issue path inside one transaction
(`fx::rates::require_bound` → `CalculatedDocument` →
`fx::issue::convert_document` → `commit_journal` → `insert_open_item` →
`fx::carry::bind_issue`) because the documents issue gate
(`issue.rs:262-269`) still blocks non-functional documents until the
controller lands registration §4 — the composed steps are exactly the
wiring described there.

| Proof | What it shows |
|---|---|
| `baseline_settlement_recognizes_ten` | §14.1 normative end to end: invoice `100 EUR` issued at feed v1 `2.0000` → ISSUE conversion binds v1, carry `200.0000`, journal `DR 1200:200 / CR 4000:200`. Receipt `100 EUR` pinned to feed v2 `2.1000` → `DR 1000:210.0000 / CR 1200:200.0000 / CR 6300:10.0000` realized gain; SETTLE conversion carries `item_carry_delta −200.0000`, `recognized +10.0000`, `rate_version_id = v2`; item `SETTLED`, carry `0.0000`. |
| `duplicate_settlement_recognizes_nothing` | The same `source_ref`/`party`/`amount`/`accounting_date` natural key under a **new** command key converges (`deduplicated: true`, same `payment_id`) before any write — no second journal, no second conversion, gain still `10.0000` exactly once. Provider-event dedupe and a `material_digest` mismatch → `DUPLICATE_CONFLICT` are also covered (provider claim + material compare). |
| `partial_settlement_proportional_carry` | Receipt `40 EUR` against the `100`-open item → proportional clear `40/100 × carry 200 = 80.0000`, journal `DR bank 84 / CR AR 80 / CR FX gain 4`; carry `120.0000`, item still `OPEN 60`. Applying the remaining `60 EUR` clears the `120.0000` residual exactly — deterministic final clear, carry `0`, gain `6.0000`, no dust. |
| `missing_rate_blocks_then_manual_unblocks` | A GBP receipt with no stored rate fails `RATE_REQUIRED` (no row written — verified by table counts). `fx.rates.manual` publishes an approved manual version (`approved_by_kind/id` = the invoking principal; unapproved rows are impossible — CHECK requires the pair). The same receipt then records `65.0000` functional at `1.3000`, parked fully on customer advance. A pinned GBP version (`rate_version_id` of the EUR version) is still `RATE_REQUIRED` — a pin binds exactly, never falls through to "any newer version". |
| `feed_update_never_rewrites_posted` | v1 `2.0000` issues + v2 `2.1000` settles; publishing v3 `3.0000` afterwards leaves the ISSUE conversion, SETTLE conversion, both journals and carry untouched (row-level recheck: `item_carry_delta`, `recognized`, journal legs byte-identical). Resolution only ever inserts new versions — posted rows bind their version id forever. |
| `replay_binds_stored_version_not_today` | Pin `rate_version_id = v1 (2.0000)` at settle while v2 (`2.5000`) already exists → the journal posts `200.0000` (v1), the SETTLE conversion binds `rate_version_id = v1`. `uow::execute` replay under the same command key re-reads the stored row set — the bound version id travels on the conversion row, no rate is re-resolved. A same-currency (USD) receipt is refused `FEATURE_UNAVAILABLE` — same-currency money stays on `payments.*`. |
| `revaluation_versioned_and_reversed` | After the partial settle (carry `120`), `fx.revaluation.run` @v3 `2.2000` writes the versioned schedule (`transaction_open 60`, `prior_carry 120`, `revalued_carry 132`, `adjustment +12`) and posts `DR 1200:12 / CR 6301:12`; carry becomes `132`. A rerun converges (`converged: true`, no second journal, line_count identical). `fx.revaluation.reverse` mirrors `DR 6301:12 / CR 1200:12`, flips the run `POSTED → REVERSED` with write-once reversal stamps, and the lines drop out of carry (`120` again). A second reversal converges to the stored run. |
| `allocation_reverse_restores_carry` | `fx.allocation.reverse` on the 40-leg: the lane reversal reopens the item, the fx REVERT conversion re-binds **the stored settle leg's `rate_id`** (not the feed) and restores `item_carry_delta +80`/`advance_delta −84` — journal `DR 1200:80 + DR 6300:4 / CR 2200:84`. Carry `200`, residual `100 EUR` re-parked at the ORIGINAL bound rate (`advance_f = residual × bound_rate`, exact — never refetched). |

## Negative invariants asserted

- **No 1:1 anywhere**: every conversion carries a real `rate_id`; the GBP
  path errors rather than defaults; a `USD` receipt is
  `FEATURE_UNAVAILABLE` (routed to `payments.*`, not a hidden identity
  conversion).
- **No refetch**: reversal/apply re-derive `BoundRate` from the stored
  conversion leg's `rate_id`; the feed table is append-only.
- **Exactness**: `rate NUMERIC(38,12)`, money `NUMERIC(28,4)`,
  `round_dp_with_strategy(MidpointNearestEven)`; residuals are the
  deterministic remainder of `carry × amount/open`, never re-priced.
- **Provenance**: every conversion stores `rate_version_id`, `rate_id`,
  `direction`, `rounding_mode`, `rounding_residual`, `journal_id` and the
  subject linkage; manual versions store the approving principal.

## Suite results (2026-10-03, `devin/e01-fx`)

- `cd apps/core && CARGO_INCREMENTAL=0 cargo test` — **195 passed /
  0 failed / 0 ignored** (the lane isn't wired into `mod.rs` until the
  controller registers it — this run proves the rest of the tree
  unchanged).
- `docker info` — Docker present; `SKIP_DOCKER_TESTS` unset — nothing
  skipped.
- `CARGO_INCREMENTAL=0 cargo test --manifest-path
  tests-container/Cargo.toml` (full suite, all test binaries) —
  **366 passed / 0 failed / 0 ignored**; `finance_fx` alone
  **8 passed / 0 failed / 0 ignored**.
- `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings`
  (apps/core) — clean.
- `CARGO_INCREMENTAL=0 cargo clippy --manifest-path
  tests-container/Cargo.toml --all-targets -- -D warnings` — clean.
- `cargo fmt --check` + `rustfmt --check` on the fx subtree and the test
  file — clean.

## Known boundaries (registration.md)

- Wired issue-path gate at `commercial/documents/issue.rs:262-269` stays
  in place until the controller applies registration §4; tests exercise
  the identical composed steps.
- Same-currency money stays on `payments.*`; `fx.*` refuses it
  (`FEATURE_UNAVAILABLE`).
- Cross-currency allocation (`payment.currency ≠ item.currency`) is
  `FORBIDDEN currency_mismatch` — multi-currency allocations stay
  disabled per acceptance.
- `payments.rs` needs no edit from this lane (see registration §5).
