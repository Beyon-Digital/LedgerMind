# E08 — Decision

## Verdict: **REJECT** — one blocking finding

The enterprise wave (E01–E07 over the accepted O06 base) is **not** accepted
on `finance-os/integration` @ `eba66e9`. The gate's independent §22.3 re-run
found the required container suite **red** on the tip. Everything else about
the wave's proof quality is clean (see below) — but a required suite failing
on the tip cannot be recorded as passed.

## Blocking findings

### B-1 — `schema_diff::seaorm_sets_cover_alembic_head_ddl` fails deterministically on `eba66e9`

- **Observed**: `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml` → **568 passed / 1 failed / 0 ignored**, exit 101. The failure is `schema_diff.rs:147` `assertion left == right failed`. Standalone re-run reproduces identically — not flaky, not environmental.
- **Root cause**: the test asserts the sorted actual fold-in table list equals a hardcoded `vec![…]` literal. In that literal, `"tenant_tax_registrations"` sits **after** `"treasury_suggestions"` (line ~383) instead of sorted before `"treasury_assumptions"`. `git blame`: the 7 `treasury_*` entries were spliced in ahead of the pre-existing `tenant_tax_registrations` line by commit `3cef665` — "wire X02: treasury module + migration 000148 + fmt" (controller-side wiring, which itself edits `schema_diff.rs` per its commit message: "schema_diff: +7 treasury_* tables").
- **Character**: test-data defect, **not** a product/schema defect — the migrated schema is complete and correct (identical 237-table sets; `left-only: []`, `right-only: []`). The expectation literal is mis-sorted.
- **Why blocking**: §22.3 is normative — the container suite must pass on the integration tip. It exits 101. The gate reports actual results; tip red is tip red regardless of defect size. Per lane rules the gate does not fix code.
- **Controller remediation** (one-line, then re-run §22.3 cmd 5): move `"tenant_tax_registrations",` from after `"treasury_suggestions",` to before `"treasury_assumptions",` in `apps/core/tests-container/tests/schema_diff.rs`.
- **Process lesson for the controller**: wiring commits that touch suite files must re-run the container suite before `merged_verified` is written — X02's lane evidence predates the splice, so its green claim was honest but stale by the time it landed.

## Freeze effect (per assignment)

- **X04** — frozen (depends on E08 acceptance).
- **A03** — frozen (depends on E08 acceptance).
- **R03** — frozen (depends on E08 acceptance; its other deps also unmet).
- **X02** — already merged (merged_verified `3cef665`); this decision does not un-merge it, but B-1 is *its wiring commit's* defect — remediation should land under controller authority on the integration branch, after which this gate re-runs cmd 5 on the new tip.

## What the gate verified positively (unaffected by B-1)

1. **All five enterprise journeys fully traced** — 54 links, 0 GAPs, 0 covered-by-composition (`journey-trace.md`); 74 enterprise tests across 7 binaries, all green.
2. **Assertions are real** — tuple-exact journal legs on raw SQL, version pins proven negatively, barrier-driven races (`pg_stat_activity` lock-waiter probe), state asserted after denials, adversarial approval binding.
3. **Failure recovery proven** — intercompany rejection/crash → visible COMPENSATION_REQUIRED + second-actor compensation; missing subsidiary → INCOMPLETE with `source_missing`; denied close commits persist gate snapshots.
4. **Authorization across pooled/silo** — group scope can't widen source access, sender can't commit receiver side, foreign tenant fails closed, capability gates deny FORBIDDEN with state.
5. **Unsupported profiles genuinely disabled** — `FEATURE_UNAVAILABLE`/`adapter_not_implemented`/`RATE_REQUIRED` all proven; no faking, no approximation, no self-certification of accounting standards.
6. **Manufactured-green scan clean** — 0 `#[ignore]`, 0 `|| true`, 1 bounded lock-waiter barrier, goldens untouched, 7/7 wave DDLs byte-identical module↔registered migration.
7. **Worker-claimed counts match gate-measured counts exactly** for all 7 lanes — no inflation anywhere.
8. fmt clean, core clippy clean, container clippy clean, `cargo test` 196/0/0, Docker 29.7.2 present, zero skips.

## Non-blocking observations (fix at leisure)

- **O-1**: TASKS.md rows **E04** and **O06** still `planned` though `merged_verified` (progress.json + git) — ledger re-sync only.
- **O-2**: `tests-container/tests/common/mod.rs` doc comment "PostgreSQL 16" vs actual `postgres:11-alpine` — stale comment (carried from O06).
- **O-3**: migration filename dates `m20261004_000147` precedes `m20261003_000148`; registry orders by sequence — tidiness only.

## Path to re-decision

Fix B-1 (one-line move in the test literal), push to `finance-os/integration`,
then re-run §22.3 command 5 on the new tip. If it runs green with all other
results unchanged, the positive findings above convert this decision to ACCEPT
verbatim — no journey or assertion re-audit needed, though the gate will
re-verify the container run end-to-end.

— E08 gate, worker lane `integration-review`, re-ran and read everything
independently on the integration tip.
