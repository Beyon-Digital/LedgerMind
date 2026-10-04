# R03 — Decision

## Verdict: CONDITIONAL-ACCEPT

The integrated SHA `78410acb63c1d2706ce2a342ce595e44b508a4f2` is **release-ready for the scoped
self-hosted/local backend release** defined in `release-authorization.md §A` (conditions R-1…R-9).
Public release, live money movement, statutory submission, jurisdiction packs, managed
multi-instance, human-principal agent profiles, and user-facing simulation remain **gated** on the
owner/provider/jurisdiction signoffs enumerated in §B — none of which this lane can or should lift.

## Why conditional, not unconditional

§25's R03 acceptance criterion — "required accounting/security/provider/license reviews complete
for activated scope" — is met *for the scope cleared*. Two required reviews exist only at a scope
this gate does not clear (license *decision* for public release; provider *review* for live
dispatch). Because the full-program release *would* include those scopes, the honest verdict is a
conditional acceptance with the boundary drawn explicitly, rather than an ACCEPT that silently
narrows "release" or a REJECT of work that is verifiably ready for its clearable scope.

## Findings

### Blocking findings for the cleared scope — NONE

- All §22.3 suites re-run green on the tip: `fmt` clean; `cargo test` **197/0/0**; clippy clean
  (`-D warnings`, both crates); Docker live; container suite **593/0/0 across 60 binaries** on real
  `postgres:11-alpine`; container clippy clean.
- Client compat: `turbo lint` exit 0; `vitest` 276/276; `golden_parity` 2/2 (SDL + wire replay).
- Prior gates all stand: P12 ACCEPT @466b5ec, G02 ACCEPT @0aa79ad, O06 ACCEPT @525266e,
  E08 v2 ACCEPT @5097c72 — each re-verified in `progress.json` and by this run's green suites
  (`schema_diff` 1/1, `finance_multibook` 13/13, `finance_operations` 5/5, `finance_jobs` 29/29).
  No reverted acceptance.
- Manufactured-green scan clean: 0 `#[ignore]`, 0 `|| true`, SKIP_DOCKER_TESTS unset.
- Perimeter additive: 941 files +310,071/−139 vs baseline, all inside `docs/finance-os`,
  `apps/core`, `.kiro`; zero `packages/`, `apps/web`, `apps/mobile` diffs.

### Non-blocking disclosed limitations (conditions, not defects)

| ID | Item | Disposition |
|---|---|---|
| F-01 | No authenticated readiness endpoint (`/health` is liveness-only) | carried from R01; condition R-3; gates managed multi-instance |
| F-02 | SSE fanout in-process only | carried from R01; condition R-4; multi-instance clients resync |
| F-03 | `REDIS_URL` declared, unwired | carried from R01; disclosed unused config |
| O-1 | `procurement.mark_paid` ↔ `payment_records` mirror unwired | O06 non-blocking observation; disclosed |
| L-1 | License decision OPEN | owner-only; gates public release — not this scope |
| L-2 | SECURITY.md contact placeholder; visibility/publishing undone | owner-only; gates public release |
| L-3 | `/api/v2/finance` REST never merged | accepted limitation (G02-recorded); finance reachable via command UoW + copilot dispatch |
| L-4 | `tests-container/tests/common/mod.rs:11` "PostgreSQL 16" comment stale (actual `postgres:11-alpine`) | cosmetic nit carried since O06 |
| L-5 | `TASKS.md` O06/E04 rows stale ("planned" vs merged_verified) | bookkeeping nit carried since E08; `progress.json` authoritative |

### Deferred surfaces — verified disabled-and-disclosed (§25 requirement)

`IFRS16_FINANCE` (`adapter_not_implemented`), non-STRAIGHT_LINE recognition profiles,
`DECLINING_BALANCE` depreciation, minority consolidation, unreviewed elimination rules,
unpinned-rate equity translation, submission-class capabilities (`SUBMISSION_ADAPTER`/
`OFFICIAL_SUBMISSION`), live PSP dispatch, legacy automation imports, human-principal agent
profiles, live model providers (fail-closed), jurisdiction packs (none ship), X04 transport
surface. Each fails closed in code, not by convention — enumerated in `acceptance-matrix.md`.

## Signoff chain

| Review | State |
|---|---|
| Accounting (E08 profile inventory) | complete |
| Security/ops (§19, this doc + P05 + gates) | complete for scope |
| Provider (K04 sandbox contracts) | complete for scope; live review pending on activation path |
| License (R02 inventory) | complete; **decision pending — owner** |
| Restore rehearsal (R01) | complete as procedure+proof; per-deployment rehearsal remains |

## Bottom line

The Finance OS backend program's merged surface passes its final independent review for the
scoped release posture. Deploying, publishing, or enabling live providers remains an explicit
owner action outside this gate — as designed.
