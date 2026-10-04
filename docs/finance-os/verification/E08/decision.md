# E08 — Decision

## Verdict: **ACCEPT** (re-decision on `5097c72` — see revision history)

The enterprise wave (E01–E07 over the accepted O06 base) is accepted into the
Finance OS backend program on `finance-os/integration` @ `5097c72`
("fix B-1: treasury_* rows sorted after tenant_tax_registrations in schema_diff").

## Revision history

- **v1 @ `eba66e9` — REJECT** on blocking finding B-1
  (`schema_diff::seaorm_sets_cover_alembic_head_ddl` red: X02 wiring commit
  `3cef665` had spliced `treasury_*` rows ahead of `tenant_tax_registrations`
  in the sorted expectation literal — a test-data defect, not a product defect;
  schema itself verified complete at 237/237 fold-in tables).
- **v2 @ `5097c72` — ACCEPT**: controller fixed B-1 on the tip (one-line move,
  as prescribed); this gate re-ran the container suite end-to-end on the new
  tip: **570 passed / 0 failed / 0 ignored across 58 binaries** —
  `schema_diff` 1/1 green, `vault_integration` (unreached in v1 because cargo
  aborts binary scheduling at the first failure) now executes 1/1. fmt
  re-verified clean, container clippy re-verified clean. All v1 positive
  findings convert verbatim per the documented re-decision path.

## Basis

1. **The required suites ran clean under the gate's own hands** (§22.3,
   sequential, `CARGO_INCREMENTAL=0`, from `apps/core`): `cargo fmt --check`
   clean; `cargo test` 196/0/0; `cargo clippy --all-targets -- -D warnings`
   clean; Docker present (server 29.7.2); container suite **570/0/0**, zero
   ignored tests — see `evidence.md` for per-binary counts; container clippy
   clean. No `|| true`, no skipped DB suite recorded as passed.

2. **Every required enterprise journey link is PROVEN by a named test, not by
   lane prose** — 54 journey links across the five journeys, 0 GAPs, 0
   covered-by-composition (`journey-trace.md`). The assertions were read in
   full: journal-leg tuple equality on raw SQL rows, version pins proven
   negatively (replay binds stored, feed updates never rewrite posted),
   barrier-driven races (`pg_stat_activity` lock-waiter probe, not sleeps),
   state asserted after denials, approval binding tested adversarially
   (wrong digest / pending / consumed all denied correctly).

3. **Failure recovery is proven, not claimed**: intercompany rejection and
   crash-between-sides drive visible COMPENSATION_REQUIRED + second-actor
   compensation with both journals standing; a missing subsidiary makes a
   consolidation run INCOMPLETE with a `source_missing` blocker while the
   included subsidiaries still translate; denied close commits persist their
   gate snapshots.

4. **Authorization is tested across pooled and silo entities**: silo/pool
   tenant fixtures; group permission cannot widen source access
   (`member_add_requires_source_membership`); sender cannot commit the
   receiver's side; foreign tenant fails closed; capability gates
   (`policy:manage`, `journal:post`, report-only auditor) all denied as
   FORBIDDEN with state asserted.

5. **Unsupported accounting profiles are explicitly unavailable, not faked**
   (`profile-inventory.md`): lease profiles DISABLED at birth — unimplemented
   adapters cannot be approved into existence; non-`STRAIGHT_LINE_MONTHLY`
   rev-rec, `ROLLUP` modifications, `DECLINING_BALANCE`, minority ownership →
   `FEATURE_UNAVAILABLE`; missing FX rate → RATE_REQUIRED (never 1:1, never
   today's rate on replay). **No self-certification of accounting standards**:
   the wave asserts mechanical invariants only, and this gate does likewise.

6. **No manufactured green** (§19.5 scan): 0 `#[ignore]`, 0 `|| true`, sleeps
   limited to a bounded lock-waiter barrier, goldens untouched, all 7 wave
   DDLs byte-identical module↔registered migration, migrator order 134→149.

## Blocking findings

**None remaining.** B-1 was fixed by the controller (`5097c72`) and re-verified
green by this gate. Worker-claimed counts matched gate-measured counts exactly
for all 7 lanes — the only defect found was a controller-side wiring splice,
already remediated.

## Unblocks

- **X04** (simulation engine) — dependency E08 satisfied.
- **A03** (specialist-agent profiles) — dependency E08 satisfied.
- **R03** (release readiness) — dependency E08 satisfied (its other deps
  X05/A03/X02/X03/R01/R02 remain on their own gates).
- **X02** — already merged during the wave; its wiring-commit defect is fixed.

## Non-blocking observations

- **O-1 (ledger drift)**: TASKS.md rows for **E04** and **O06** still read
  `planned` though both are `merged_verified` (progress.json + git). Same
  class as O06's A02 nit — the table needs a re-sync; no code impact.
- **O-2 (stale doc comment)**: `tests-container/tests/common/mod.rs` says
  "PostgreSQL 16" while the suite runs `postgres:11-alpine` (carried nit from
  O06; still accurate to flag, still non-blocking).
- **O-3 (migration filename dates)**: `m20261004_000147` precedes
  `m20261003_000148` alphabetically-by-date but the registry orders by sequence
  number — correct, noted for tidiness.
- **O-4 (process)**: wiring commits that edit suite files must re-run the
  container suite before `merged_verified` is written — B-1's root cause.

— E08 gate, worker lane `integration-review`, re-ran and read everything
independently on the integration tip.
