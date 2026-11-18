# Finance OS — current implementation direction

## Current status (18 November 2026)

The hard cutover below is complete: all 14 tasks (HC00 to HC13) in [tasks.json](hard-cutover/tasks.json) are `merged_verified`. The text under "Active directive" and "Stage checks" is the original program description and is kept as history; where it says only HC00 is ready or that tasks "remain planned", it is out of date.

Next program: [AI-run tax and business suite roadmap](../roadmap/2026-11-ai-run-suite.md), with [ADR-0011](adr/0011-policy-bounded-ai-autonomy.md) (policy-bounded AI autonomy) and [ADR-0012](adr/0012-shared-design-system-migration.md) (shared design system).

## Active directive: one canonical finance runtime

The owner requested a hard migration to the new Finance OS architecture, fixes for the code-parity review, and removal of obsolete implementation. The migration changes compatibility strategy, not financial-history or safety guarantees.

**Start here:** [Hard-cutover handoff](hard-cutover/HANDOFF.md). For the implementing agent: [Kickoff](hard-cutover/KICKOFF.md).

| File | Purpose |
|---|---|
| [ADR-0010](adr/0010-finance-only-hard-cutover.md) | Explicitly supersedes indefinite legacy financial compatibility; records final architecture and deletion boundaries |
| [Code review](hard-cutover/REVIEW.md) | All ten findings, pinned source evidence, confidence and reproduction requirements |
| [Implementation handoff](hard-cutover/HANDOFF.md) | Fixes, canonical storage/runtime, every supported client, operator migration, retirement and release gates |
| [Acceptance matrix](hard-cutover/ACCEPTANCE.md) | HC-T01..HC-T27 final checks, plus original accepted-domain coverage |
| [Task ledger](hard-cutover/tasks.json) | One mutable state source; 14 tasks, dependencies, stage checks and evidence |
| [Kickoff prompt](hard-cutover/KICKOFF.md) | Instructions to execute the work in the correct order |

The review is pinned to `d0452d80c174571f6f34dd6354b1741764e8f8f9` (source build `397fd1d21f439b16817657b840f99cdddc5a5ccf`). An implementing agent must rebaseline current main before editing code. **This PR is review/handoff material plus a planning validator; it does not implement or deploy the runtime migration.**

## Precedence and historical material

For this program: owner hard-cutover direction -> ADR-0010 -> hard-cutover handoff/acceptance/task ledger -> existing handoff and domain contracts for unaffected behavior. Root AGENTS.md points here. Earlier-wave `PLAN.md` and `handoff.md` are marked SUPERSEDED at top; the earlier-wave ledgers (`TASKS.md`, `progress.json`) are archived under `archive/`; `execution-plan.json`, `controller-prompt.txt`, compatibility ADRs and gate reports record the earlier implementation wave — none of these prove this cutover is done. The old command/posting preservation rules are superseded only where they conflict with explicitly retiring the old financial runtime.

Exact money, one event-sourced truth, tenant isolation, audit, idempotency/provider identities, approvals, historical migration semantics and safe recovery remain mandatory. Keep working shared primitives, account master data and nonfinancial services unless the caller/dependency inventory proves replacement is required. Port useful tests, then delete obsolete runtime paths. History and migration-only fixtures may remain clearly archived and non-executable.

## Stage checks are not premature final acceptance

`acceptance_ids` in tasks.json identifies final cases a task contributes to. `required_checks` defines that task's stage-specific completion evidence. HC00 can finish after a truthful baseline/inventory, even when baseline defects remain; HC01 establishes verification infrastructure without pretending later runtime fixes exist. HC10 gates rehearsal, HC11 removes legacy implementation, and HC12 alone requires PASS evidence for all 27 final cases on the cleaned build. This avoids demanding final deletion before the task that performs deletion can start.

`merged_verified` requires a full integrated SHA, existing repository-relative evidence paths, and PASS results for all stage checks with positive execution counts, zero failures/skips and actual commands. Gate tasks additionally need an independent reviewer and matching source SHA. These are structured assertions for human review; a validator cannot verify that claimed logs are truthful or replace rerunning tests.

Run from repository root with Python 3.9+:

```bash
python docs/finance-os/hard-cutover/validate_plan.py --ready
python docs/finance-os/hard-cutover/validate_plan.py --check-ready HC00
python -m unittest discover -s docs/finance-os/hard-cutover -p 'test_validate_plan.py' -v
```

Initial output: only HC00 is ready. All implementation tasks remain planned. The planning validator and its 12 unit tests were run locally while preparing this PR; these are not finance, database, browser, worker or mobile test results. The uploaded validator/test blob hashes match the tested files.

No automatic merge, production cutover, destructive data purge or live-payment activation is authorized by this PR.
