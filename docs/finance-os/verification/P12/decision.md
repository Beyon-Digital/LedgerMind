# P12 — Foundation gate decision

## Verdict: **ACCEPT** (foundation accepted; one recorded hygiene gap)

Reviewed: `finance-os/integration` @ `0e179d85fb46f44648b69b7706b72282781dcbfa`
(base `3e031d4e`). Contract `finance-os-contracts/1.0.0`.

## Why ACCEPT

All seven §22.1 P12 criteria PASS with personally-executed evidence
(`gate-checklist.md`):

- 348 executed tests, 0 failures, 0 ignored/skipped: `cargo test` 160/0/0,
  `tests-container` 188/0/0 across 25 binaries — including all 149 finance
  proofs. Docker gate green, `SKIP_DOCKER_TESTS` unset: nothing skipped.
- Both clippy runs clean under `-D warnings`.
- The foundation is **purely additive**: +56,535 insertions, 0 deletions
  across 240 files; outside the owned finance/test/migration/docs trees the
  only change is `pub mod finance;` in `lib.rs`. Existing-tenant surface
  (schema goldens, GraphQL perimeter, REST perimeter, web client) provably
  preserved — `schema_diff` matches frozen Alembic-head goldens, vitest
  276/276, `eslint --max-warnings=0` clean, local boot healthy with the
  correct GraphQL-vs-HTTP auth shapes.
- Local boot also exercised the real bootstrap path: all registered
  migrations (catalog 000003–000004, tenant 000114–000121) applied to a
  fresh seed tenant — the registered chains run end-to-end, not just in
  fixtures.
- The independent review (`independent-review.md`) read the test code for
  every lane's critical invariant: races are Barrier-driven, assertions
  are count/exact-match based, crash-recovery uses real
  `pg_terminate_backend`, staleness uses a real `authorization_version`
  bump, fail-closed no-oracle equality is asserted directly. All four
  TASKS.md reconciliation decisions (legal_entity collision, idempotent
  DDL, posting deadlock, `principal_kind` widen) are correctly reflected in
  merged code; module ↔ registered migration SQL is byte-identical where
  the convention requires it. No manufactured green found.

## Recorded gaps (non-blocking; do NOT roll into downstream lanes silently)

1. **`cargo fmt --check` fails on 51 files.** 12 pre-existing non-finance
   files (baseline recorded "8" — an undercount) + **39 finance/\*\* files
   introduced by the merged lanes** (commands, evidence, identity,
   jobs/effects, migration, workflow — authorization/context/posting are
   clean). §22.3 says report drift precisely rather than fix it in this
   package. **Recommended follow-up:** a standalone controller chore commit
   running `cargo fmt` on the integration branch before the fmt gate is
   expected green downstream; the fmt drift is otherwise a permanent red
   in every future §22.3 run.
2. `principal_kind` width lives in two places by design: P06 DDL
   (`VARCHAR(16)` snapshot) + P11 additive widen (`VARCHAR(24)`). Consistent
   — noted so later readers don't mistake the module file for current
   state.
3. Harness "no sleeps" wording is slightly overstated (3 bounded
   `pg_stat_activity` waiter-polls) — cosmetic.
4. Carried-forward baseline gaps unchanged: CORS missing PUT +
   `idempotency-key`/`last-event-id` (recorded in baseline.json).

## Blocking findings

None.

## Conditions on the verdict

- ACCEPT covers the **foundation** (P02–P11 merged state) only. Downstream
  gates (G02/O06/E08/R03 per §22.1) own their own criteria.
- If any future change modifies `finance/**` outside a dedicated fmt-only
  commit, the fmt drift attribution above (39 finance files) must be
  re-derived — the drift set will no longer be separable by path.
