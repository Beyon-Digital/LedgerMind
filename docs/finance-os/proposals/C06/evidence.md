# C06 — Evidence

Real-Postgres proofs in
`apps/core/tests-container/tests/finance_corrections.rs`
(testcontainers, `postgres:11-alpine` / PostgreSQL 11 — the tag
`Postgres::default()` resolves to in testcontainers-modules 0.12.1; the
fixture applies every lane's byte-identical DDL including
`corrections::ddl::TENANT_DDL`, byte-identical to the proposed migration
`m20261003_0000ALLOCATE_create_settlement_corrections`). Every test
drives the public `corrections::service` functions through the real
`uow::execute` — envelopes, idempotency keys, `SET LOCAL search_path`,
capability gates — and asserts against raw SQL on the settlements +
AR/AP + journal tables.

| Proof | What it shows |
|---|---|
| `credit_apply_preserves_residual_math` | §25 partial-payment-then-credit: invoice 120 receives a 60 payment, then an AR credit note's settlement applies 60 through the same locked allocation path — item `SETTLED`, never negative outstanding; settlement residual re-derives exactly. |
| `credit_residual_partial_applies` | Credit residual is a first-class balance: a 100 credit note applies 60 to an invoice — residual `40.0000` remains `OPEN` for a later apply, item open drops to `60.0000`. |
| `debit_note_apply_consumes_bill` | AP mirror: a vendor debit note settlement applies through `ap` lane — bill settles, `ap_allocation_events` carries the APPLY fact. |
| `refund_clawback_frees_and_consumes` | §25 refund = unapplied residual first + explicit allocation claw-back: receipt 150 (120 applied + 30 unapplied) refunds 100 — the standing allocation reverses through the lane `allocations::reverse` (per-allocation identity `reverse:{allocation_id}`, reclass journal `pay:{payment}#reverse:{alloc}`), the item reopens, REFUND money-out posts `DR customer advance / CR bank` linked to the original. |
| `refund_within_unapplied_needs_no_clawback` | A refund fully inside the unapplied residual touches no allocations — separate money event, original's unapplied decreases by exactly the refund, zero allocation events appended. |
| `vendor_refund_returns_money_and_reopens_bill` | AP vendor refund is money-IN (`REFUND`/`IN`/`AP`/linked — the widened `c06_payment_shape`): `DR bank / CR vendor advance`, the named bill allocation claws back and reopens, bill B stays settled. Bank nets `−400` (paid 1000, vendor returned 600). |
| `whole_receipt_reversal_reopens_exact` | §25 reversal reopens the exact applied balances: receipt 200 across two items (120+80) reverses — both items reopen in full, per-allocation reclass journals restore control↔advance, the residual mirrors `DR advance / CR bank` (bank nets `0.0000`, AR control nets the reopened receivables `240.0000`), record `REVERSED` + unapplied stamped `0`, settlement frozen `REVERSED` with residual intact, `REVERSED` event + `REVERSAL` registry row. No provider dispatch — bookkeeping reversal only. |
| `reversal_with_unapplied_residual_mirrors_whole` | A receipt with parked unapplied cash mirrors the FULL residual (applied claw-back goes through the reclass; the unapplied remainder lands in the mirror) — one journal moves the whole residual, nothing stranded. |
| `correction_wrong_amount_no_stranded_residual` | §25 wrong-amount correction composes reversal + re-record under ONE idempotency identity: receipt 150 corrected to 120 — original REVERSED, corrected RECEIPT 120 applies fully, every moved amount lands explicit (old item reopened, new allocation booked, `unapplied_amount=0`), `CORRECTION` registry row links original→corrected, only the corrected source_ref exists among RECEIPTs. |
| `correction_wrong_party_moves_money` | Wrong-party correction: receipt against customer A's invoice corrects to customer B — A's item reopens `OPEN 120`, B's settles; the moved amount lands explicit as a new allocation on B, never stranded. |
| `correction_replay_is_byte_stable` | Idempotent replay: same key re-executed returns the recorded outcome byte-for-byte (`correction_id`, `corrected_payment_id`, journal ids identical) — no second reversal, no second record; `settlement_corrections` count stays `1`. |
| `concurrent_corrections_linearize` | §11.3 lock contract under a RaceGate (tokio Barrier, no sleeps): 3 racers — a whole reversal vs two corrections on the same payment — release simultaneously; the committed outcome is a total order (exactly one winner owns the reversal; losers exit with `FORBIDDEN`/`RETRYABLE_CONFLICT`/`VERSION_CONFLICT`-class errors, never partial writes); final state consistent — items either all reopened or corrected-once, `settlement_corrections` rows = winners only. |
| `provider_chargeback_dedupes_under_redelivery` | §25 provider reversal dedupe: provider-sourced receipt charges back through `corrections.refund.apply` claimed on `(provider, source_event_id)` — the re-delivered webhook REPLAYs the recorded outcome (same payment_id/events), `payment_source_events` count `1`, bank moves once, the `payments.chargeback_review` WorkItem (queue `collections`) exists exactly once. |
| `credit_note_void_unwind_reopens_items` | C03's logged gap fixed by `corrections.credit.unwind`: a credit note consumed 60 into an invoice is then VOIDed — the unwind reverses the consumed allocation through the lane primitive (no reclass journal — the void journal already mirrored it), the item reopens `0.0000|120.0000|OPEN`, the note's settlement closes `REVERSED`, `UNWIND` registry row. Lazy no-op when nothing was consumed (`unwound:false` truthfully). |

## Suite results (2026-10-03, `devin/c06-corrections`)

- `cd apps/core && CARGO_INCREMENTAL=0 cargo test` — **195 passed / 0
  failed / 0 ignored** (the lane isn't wired into `mod.rs` until the
  controller registers it — this run proves the rest of the tree
  unchanged).
- `docker info` — Server reachable; `SKIP_DOCKER_TESTS` unset — nothing
  skipped.
- `CARGO_INCREMENTAL=0 cargo test --manifest-path
  tests-container/Cargo.toml` (full suite, every lane's binaries incl.
  this one) — **all targets green: ~330+ tests passed / 0 failed /
  0 ignored**; `finance_corrections` alone **14 passed / 0 failed /
  0 ignored**.
- `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings`
  (apps/core) — clean.
- `CARGO_INCREMENTAL=0 cargo clippy --manifest-path
  tests-container/Cargo.toml --all-targets -- -D warnings` — clean.
- `finance_corrections` was re-run after the final lint refactor:
  **14 passed / 0 failed / 0 ignored**.

## Concurrency & safety model (verified above)

- Lock order inside a command tx: settlement row `FOR UPDATE`, then the
  lane `allocations::reverse` takes item locks in stable `open_item_id`
  order — the same settlement-first direction as C03/C04/C05, no
  cross-command cycles. The 3-way race proves linearization: the second
  reversal reads the REVERSED lifecycle under the lock and exits
  truthfully instead of double-crediting.
- **Why the lane primitive, not `payments::reverse`**: C05's
  `append_payment_event` identities are `(command_id, kind)` — one
  `ALLOCATION_REVERSED` event per command. Corrections reverse N
  allocations in one `uow`, so they drive `ar_/ap_ allocations::reverse`
  directly (per-command identity slots `reverse:{allocation_id}`) and
  post the C05 reclass journal + once-per-command payment bookkeeping
  themselves — same external facts, no identity collision.
- Every correction path is append-only: `settlement_corrections` rows
  insert (`ON CONFLICT DO NOTHING` — replay inserts nothing), payment
  bookkeeping is `mark_payment_reversed` (lifecycle stamp under CAS)
  + appended `payment_events`; no existing settlement/allocation row is
  edited — reversal/reopen is the lane's own event-driven mechanism.
- Provider dedupe claims (`payment_source_events` unique
  `(entity_id, provider, source_event_id)`) happen BEFORE any writes —
  a re-delivered webhook replays the recorded outcome verbatim.
- `update_payment_unapplied`/`mark_payment_reversed` CAS on a freshly
  re-read `row_version` — the record is re-locked under `FOR UPDATE`
  after the allocation drive bumps it, so no stale-row write can slip.
