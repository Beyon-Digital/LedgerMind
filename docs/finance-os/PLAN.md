# LedgerMind — Finance OS Backend Upgrade Plan (SUPERSEDED)

> **Superseded 2026-10-05 by `hard-cutover/HANDOFF.md` + ADR-0010 (hard
> cutover to one canonical finance runtime).** Retained as the historical
> record of the earlier implementation wave — the dual-runtime compatibility
> strategy it describes is no longer the direction. Current state lives in
> `hard-cutover/tasks.json`.

Canonical planning area for expanding `apps/core` into a full Finance OS
backend. This file is the executive plan; normative behavior lives in the
linked sources.

## Sources of truth (do not fork)

| Document | Role |
|---|---|
| [`handoff.md`](./handoff.md) | Behavior, architecture, schemas, invariants, per-package specs (supplied 2026-10-02, baseline `3e031d4`) |
| [`controller-prompt.txt`](./controller-prompt.txt) | Controller instructions supplied with the handoff |
| [`execution-plan.json`](./execution-plan.json) | 51 work packages, dependencies, lanes, allowed paths — the canonical DAG |
| [`TASKS.md`](./TASKS.md) | Canonical task ledger and progress log |
| [`progress.json`](./progress.json) | Machine-readable state for `verify_execution_plan.py` |
| [`adr/`](./adr/) | Locked architecture decisions (P01) |
| [`contracts/v1/`](./contracts/v1/) | Locked cross-module contracts (P01) |
| [`migrations.json`](./migrations.json) | Central migration-ID allocation register |
| `.kiro/specs/finance-os-backend/` | Repo-convention spec traceability (EARS requirements index) |

**Pack gap:** `Acceptance_Test_Matrix.md` / `acceptance-tests.json` (136
Given/When/Then scenarios) and the original `verify_execution_plan.py` /
`progress.example.json` / `execution-plan.json` were referenced by the handoff
but not attached. `execution-plan.json` + verifier + progress file were
reconstructed from handoff §25 and are now canonical; the §25 per-package
acceptance criteria stand in for the matrix until it is supplied.

## Goal

An extremely simple product experience — **Home, Tasks, Money, Ask** — over a
rigorous backend: one event-sourced ledger as accounting truth, exact decimal
money, tenant isolation, durable jobs, evidence provenance, bound approvals,
and progressive Copilot domain registration. No visual redesign, no new
clients, no Relay/gRPC revival, no production money movement.

## Milestones

1. **P12 — Foundation gate.** Migrated tenant-safe foundation: org/entity
   directory, books/periods/dimensions, command kernel with idempotent
   receipts, book-aware posting at exact parity with the legacy primary-book
   projection, outbox/jobs, evidence, workflow primitives, legacy
   compatibility preserved.
2. **G02 — SME gate.** One complete money-in/money-out loop:
   invoice → partial/full receipt → bank match; bill → approval → payment →
   bank match; corrections, duplicates, aging, subledger tie-out;
   evidence-grounded Copilot reads/proposals.
3. **O06 — Operations gate.** Expenses, procurement, inventory, projects,
   recurring schedules — all reusing accepted kernels.
4. **E08 — Enterprise gate.** FX, secondary books, scheduled accounting,
   intercompany, consolidation, close orchestration.
5. **R03 — Release review.** Deployment/restore/security/upgrade evidence +
   explicit activation approvals. A scoped local/self-hosted SME release may
   be reviewed after G02 + R01 + R02 without waiting for enterprise work.

## Orchestration

- **One controller** (this session and successors) owns integration and all
  shared surfaces listed in `execution-plan.json → controller_owned_paths`
  (root router/AppState, existing ledger/routing internals, migration
  registries, lockfiles, Copilot global registries, api-client exports, CI).
- **≤4 workers** run concurrently, one branch per task off
  `finance-os/integration`, draft PR back to it. Workers submit shared-surface
  integration fragments under `docs/finance-os/proposals/<TASK>/`; the
  controller integrates serially.
- **Dependencies**: a task starts only when every prerequisite is
  `merged_verified` on the integration branch — code on another unmerged
  branch never counts. Check with
  `verify_execution_plan.py --state progress.json --check-ready <TASK>`.
- **Migration IDs**: allocated centrally in `migrations.json` from current
  integration HEAD. Never reuse a number; never edit applied migrations.
- **Cargo discipline**: one cargo process per shared `target/`; always
  `CARGO_INCREMENTAL=0`; sequential runs of `cargo fmt --check`, `cargo test`,
  `cargo clippy --all-targets -- -D warnings`, and the Docker-backed
  `tests-container` suite (Docker required — a skipped suite is BLOCKED).

## Locked decisions (ADR index, all in `adr/`)

| ADR | Decision |
|---|---|
| 0001 | Modular monolith `apps/core` + explicit workers; no microservices, no second ledger |
| 0002 | One financial tenant per legal entity; organizations group entities, never merge tenant data |
| 0003 | One accounting truth (event stream) + versioned book read models; legacy projection = primary book only |
| 0004 | Contracts before modules; vertical slices over big-bang |
| 0005 | Deterministic financial logic; AI is a constrained caller |
| 0006 | No global exactly-once; at-least-once + durable dedupe + OUTCOME_UNKNOWN |
| 0007 | No cross-database data-plane transactions |
| 0008 | New `/api/v2/finance/*` surface; `/api/v1/*`, `/graphql`, local endpoints preserved via adapters |
| 0009 | Advanced scope feature-gated: `FEATURE_UNAVAILABLE` > fake/incomplete |

Cross-cutting invariants FIN-001…FIN-018 (tenant confinement, exact
arithmetic, atomic business effect, idempotent commands, approval integrity,
period integrity, truthful outcomes, durable workflow, no double recognition,
attributed evidence, migration preservation, limited automation, operational
honesty) are normative per handoff §4 and indexed in
`.kiro/specs/finance-os-backend/requirements.md`.

## Immediate wave (eligible now)

| Task | Lane | Why now |
|---|---|---|
| P02 | verification | Harness first — races/replay/fault injection prove the kernels |
| P03 | identity | Org/entity catalog unblocks P05 authorization |
| P04 | accounting-context | Books/periods/value types unblock P05, P07 |
| R02 | documentation | OSS governance; cheap, independent |

Next wave after merge: P05 (needs P02+P03+P04), then P06 (P05+P02), then
P07/P08/P09 fan out.

## Escalation (do not self-approve)

Escalate to the owner: accounting-policy changes, tenant-boundary changes,
destructive migrations, public-contract changes, live payment authority,
jurisdiction/statutory profiles, licensing/repository visibility, production
infrastructure. Everything else is the implementer's call per the handoff.
