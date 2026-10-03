# O03 — Evidence

Real-Postgres proofs in `apps/core/tests-container/tests/finance_inventory.rs`
(testcontainers, `postgres:11-alpine` / PostgreSQL 11 — the tag
`Postgres::default()` resolves to in testcontainers-modules 0.12.1; Docker
Engine 29.7.2; same byte-identical `inventory::ddl::TENANT_DDL` as the
proposed migration `m20261003_0000ALLOCATE_create_finance_inventory` —
requesting **tenant_template `000134`**). Every test drives the public
service functions through the real `uow::execute` — typed command
envelopes, idempotency keys + receipts, `SET LOCAL search_path`,
capability gates — and asserts against raw SQL on the inventory + kernel
tables.

| Proof | What it shows |
|---|---|
| `weighted_average_layer_math_exact` | Receipt 10 @ 100 + receipt 10 @ 200 folds to layer (20, 3000.0000, avg 150); issue 12 removes `round4(12 × 150) = 1800.0000` COGS DR 5100 / CR 1300 in the same commit; post-fold layer (8, 1200.0000, 150). Every figure exact — `NUMERIC` everywhere, no dust. |
| `weighted_average_full_draw_clears_value` | The dust rule: 5 @ 100.01 then a partial issue leaving 0.00000001-scale residue, then a draw of the FULL remaining qty removes the WHOLE residual value — post-fold layer is exactly `(0, 0.0000, 0)` — no fractional dust stranded. |
| `issue_on_empty_stock_denied` | Issue on an empty balance is a typed `INSUFFICIENT_RESIDUAL`/`FORBIDDEN` denial BEFORE any write — no movement, no journal, no layer. |
| `failed_issue_rolls_back_stock_and_ledger` | An issue that fails inside the tx (denied capability / overdraw) leaves stock AND `book_journals` untouched — the journal, movement, layer and balance update all live in the one UoW transaction, so the refusal is atomic. |
| `concurrent_issues_cannot_violate_stock_policy` | N parallel issues racing on a near-empty balance under `RaceGate`: exactly one commits the draw (`qty_physical` ends at the residue), losers take recorded denials — physical can never go negative and `reserved ≤ physical` holds as a storage CHECK. |
| `receipt_replay_does_not_double_add` | Same `ReceiptSpec` under the same idempotency key replays `Execution::Replay` — one movement, one journal, one layer; physical = the single fold. |
| `reservation_overallocate_fails_and_consume_drains` | `available = physical − reserved` enforced: reserve 7 of 10 → available 3; a second reserve of 4 fails `reservation_overallocate`. An issue bound to the reservation consumes outstanding (reservation drains → `CONSUMED`, `closed_command_id` stamped); release of the remainder decrements to zero → `RELEASED`. Event spine `CREATED>RELEASED|CONSUMED` append-only. |
| `backdated_movement_before_issue_rejects` | A movement dated before the latest priced-outbound (`ISSUE`) on that item+warehouse rejects `backdated_before_issue:<date>:<latest>` — the previously posted COGS journal is byte-identical afterwards (never silently mutated). Equal-date and later-date movements are unaffected. |
| `transfer_preserves_qty_value_through_in_transit` | Dispatch moves qty+value to in-transit at the layer average (TRANSFER_OUT, no journal); a partial receive folds the destination at `qty × unit_cost`; the final leg takes the whole remaining in-transit value — group qty+value preserved exactly, transfer → `COMPLETED` on drain. |
| `transfer_cancel_returns_remainder_to_origin` | Cancel returns all remaining in-transit qty+value to the origin warehouse (TRANSFER_IN at the dispatch unit cost) → `CANCELLED`; no value leaks. |
| `landed_cost_adjustment_moves_average` | `ADJUST:VALUE` +120 landed-cost corrects the layer value without touching qty — average moves 100 → 112 and the NEXT issue prices at the moved average (posted COGS unchanged — corrections apply forward only). |
| `stock_take_qty_adjustment_derives_value` | `ADJUST:QTY` +2 derives `+2 × avg = +20.0000`; −4 shrink removes `4 × avg` with the full-draw dust rule; a QTY adjust carrying an explicit `value_delta` refuses (`value_delta_implicit`). |
| `return_issue_restores_at_average` | `issue{is_return}` puts issued goods back into stock at the layer average — inbound `+qty`/`+value` (DR inventory / CR offset), no availability bound, no reservation draw. |
| `uom_conversion_folds_in_base_units` | `CASE = 12 EA` declared on the item: receipt of 2 CASE @ 120/CASE folds `24 EA` at `240.0000` → base unit cost 10. An undeclared UOM refuses `RESOURCE_NOT_FOUND`. |
| `zero_value_and_zero_qty_rules` | Zero-qty refuses `qty_not_positive` on every movement kind; a zero-VALUE issue folds at cost 0 and posts NOTHING (`journal_skipped: "zero_value"` — `book_journals` count stays 0); a zero VALUE-delta adjust refuses `value_delta_zero`. |

## Suite results (2026-10-03, `devin/o03-inventory`)

- `cd apps/core && CARGO_INCREMENTAL=0 cargo test` — **195 passed / 0
  failed / 0 ignored**.
- `docker info` — Server 29.7.2 (`SKIP_DOCKER_TESTS` unset — nothing
  skipped).
- `CARGO_INCREMENTAL=0 cargo test --manifest-path
  tests-container/Cargo.toml` (full suite, all test binaries incl. this
  lane) — **373 passed / 0 failed / 0 ignored**; `finance_inventory`
  alone **15 passed / 0 failed / 0 ignored**.
- `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings`
  (apps/core) — clean.
- `CARGO_INCREMENTAL=0 cargo clippy --manifest-path
  tests-container/Cargo.toml --all-targets -- -D warnings` — clean.
- `cargo fmt --check` — clean (all files `rustfmt --edition 2021`).

## Concurrency & safety model (verified above)

- Lock order inside a posting command tx: entity posting-profile lock
  (`stock::lock_profile_for_posting` — `record_first_posting` on first
  use, `lock_profile_key_share` thereafter, mirroring the commercial
  bridge's FOR SHARE re-lock) → stock balance `FOR UPDATE` →
  reservation/transfer row `FOR UPDATE` → P07 sorted account locks inside
  `posting::commit_journal` via `bridge::run` in-transaction. Aggregate →
  stock → account tiers; no inversions.
- The balance row is the stock-tier serialization point —
  `ensure_balance` + `FOR UPDATE` — with `qty_physical ≥ 0`,
  `qty_reserved ≥ 0`, `qty_reserved ≤ qty_physical`, `value ≥ 0`,
  `unit_cost ≥ 0` as storage CHECKs behind the in-code invariants.
- Guard triggers freeze write-once identity (item/warehouse/location
  names + account bindings + SKU; balance identity + monotonic
  `last_movement_seq`; transfer dispatch facts incl.
  `dispatch_movement_id`), enforce transition matrices
  (`reservation ACTIVE → RELEASED|CONSUMED`,
  `transfer IN_TRANSIT → COMPLETED|CANCELLED`), and make movements /
  valuation layers / reservation events / UOM conversions / source lines
  append-only.
- Backdating is a *rejection*, not a re-write: `MAX(accounting_date)`
  over `ISSUE`/`RETURN_ISSUE`/`TRANSFER_OUT` on the same stock site is
  the hard floor — a revaluation workflow can replace the rule later;
  posted COGS is never silently mutated (§13.3, contract-impact.md §5).
- `inv_stock_movements.transfer_id` is `DEFERRABLE INITIALLY DEFERRED` —
  the only deferred FK: the dispatch movement names its transfer row
  before it exists inside the same command tx (checked at COMMIT; both
  inserts happen in the one transaction).
- Deterministic identities: every row's PK derives
  `digest::*_identity(command_id, slot)` — command replay reproduces the
  same keys, so `Execution::Replay` short-circuits before any write and a
  retried commit cannot double-fold.
- Zero-quantity is always refused (`qty_not_positive`); zero-VALUE folds
  are legal and post no journal (`journal_skipped: "zero_value"` in the
  result — receipt/issue/adjust all carry the rule).
