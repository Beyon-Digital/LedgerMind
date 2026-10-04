# G02 — Decision: **ACCEPT**

Decided by the `integration-review` lane on
`finance-os/integration` @ `e2b3d6342a09655dada6a8ed7957dedb3e3a9d42`
(contract `finance-os-contracts/1.0.0`).

## Verdict

**ACCEPT** — the merged SME wave (C01–C08, K01–K04, A01–A02) satisfies the
G02 acceptance contract on real, independently re-run evidence.

## Basis

1. **All §22.3 commands re-executed by the reviewer, sequentially** —
   results in `evidence.md`: fmt clean, `cargo test` 195/0/0, clippy
   `-D warnings` clean, Docker present, container suite **358/0/0**
   executed (zero skipped — `SKIP_DOCKER_TESTS` unset), container clippy
   clean. The wave grew the container proof surface from 188 (P12) to
   358 tests.
2. **Journey trace complete — zero GAPs** (`journey-trace.md`). Every
   link of both §11 journeys cites a named test whose assertions were
   read: the §11.5 literal (100 + TEST_PROFILE 20 → 120; receipts 40/80;
   provider-event re-drive dedupes; exact reopen on reversal) is proven
   in `ar_journey_receipts_dedupe_and_reopen`, mirrored AP-side in
   `ap_journey_payment_allocates` and
   `prepare_approve_release_sandbox_executes`. Bank import dedupe,
   K02 candidate math (incl. proptests), K03 one-tx commit + non-dup
   across command surfaces, tie-out close with all dispositions, C08
   falsifiable tie-out + sourced money snapshot, and A02 cited reads +
   never-executing bound previews all verify end-to-end.
3. **Independent audit clean** (`independent-review.md`). Assertions are
   exact (verbatim journal strings, row counts, lifecycle states, typed
   error codes), races are `RaceGate`-barrier-driven (18 files), crash
   proofs use real `pg_terminate_backend`, no `#[ignore]`, no `|| true`,
   no deleted or weakened test files, migration module↔registry SQL
   byte-identical for all six wave migrations, `schema_diff` proves the
   registered set reproduces the frozen goldens.
4. **Acceptance criteria met** (§25 G02): partial/full/duplicate/reversed
   payments exact ✓; no skipped DB/API proofs ✓; current clients compile
   and pass unchanged (web lint 0, vitest 276/276, GraphQL golden parity
   2/0/0) ✓; shared contracts published — `finance-os-contracts/1.0.0`
   locked and the `sme.*` tool surface (14 contracts) registered on the
   REST perimeter ✓.
5. **§11.5 safety posture preserved**: live money movement remains
   gated — `RELEASED_LIVE` parks, live PSP dispatch requires a bound
   activation approval (`live_dispatch_denied_absent_activation_approval`),
   previews never execute, and advisory surfaces deny unscoped/malformed
   calls by default.

## Non-blocking observations (recorded, do not gate)

- TASKS.md records A02 as "12 contracts (7 reads + 5 previews)"; merged
  reality is 14 (10 reads + 4 previews) — a strict, fully tested superset.
  Controller may want to reconcile the ledger entry.
- No dedicated test invokes `sme.preview_record_receipt` by name; it is
  declared in `TOOLS`, dispatched through the shared, fully-tested
  `preview_record` handler, and covered by the generic
  gate/dedupe/non-execution proofs. Thin-but-shared coverage.
- The `tests/common/mod.rs` "PostgreSQL 16" comment remains stale vs the
  resolved `postgres:11-alpine` image (carried from P12, cosmetic).

## Unblocks

Per §25, an ACCEPT gate unblocks the next wave: post-G02 packages (the
O##/E##/R## chain that `depends_on: G02`) may proceed.
