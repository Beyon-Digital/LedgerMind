# Agent kickoff — LedgerMind Finance OS hard cutover

You are the implementation controller for Beyon-Digital/LedgerMind. Complete the code-parity remediation and hard migration requested by the owner. This is an implementation task, not another plan-only or color/style pass. Do not declare success because Rust modules exist or old gates say merged_verified.

## Read in order

1. Root AGENTS.md and applicable scoped repository instructions.
2. docs/finance-os/adr/0010-finance-only-hard-cutover.md.
3. docs/finance-os/hard-cutover/REVIEW.md.
4. docs/finance-os/hard-cutover/HANDOFF.md.
5. docs/finance-os/hard-cutover/ACCEPTANCE.md and tasks.json.
6. Existing docs/finance-os/handoff.md and relevant contracts for preserved domain semantics, plus actual runtime code and tests.

The hard-cutover directive supersedes indefinite legacy financial API/GraphQL/writer preservation, but never financial history, exact money, tenancy, audit, approval or idempotency guarantees. Do not follow old compatibility instructions into preserving two financial engines.

## First actions

Fetch remote main and open work. Record the exact source SHA and assess differences from reviewed d0452d80c174571f6f34dd6354b1741764e8f8f9. Start a new integration branch from current main, not a stale completed finance-os branch. Preserve other agents' work; no force pushes or direct writes to main.

Run the baseline suites in an isolated working environment. Verify real PostgreSQL/Docker availability and actual executed/skipped counts; missing DB is BLOCKED. Read actual financial caller/writer paths, not just comments. Produce the inventory, retirement, coverage and cutover manifests specified in HC00. Confirm legacy/account-master/foreign-key dependencies before deleting anything.

Run `python docs/finance-os/hard-cutover/validate_plan.py --ready`. That validates planning data only; it is not evidence that finance code is safe. Only update a task to merged_verified when its dependency code is integrated and its named acceptance evidence exists on the tested source. No second mutable task ledger.

## Required execution order

HC00 -> HC01 -> HC02 -> HC03 are sequential. These establish inventory, real verification, operation authorization/period/book isolation, and the canonical event/projection boundary.

After HC03, HC04 (typed API), HC05 (workers), HC08 (operator migration), and HC09 (performance) may run concurrently in disjoint worktrees, at most four workers. HC06 (real Copilot/MCP integration) and HC07 (all clients/CORS/SSE) start only after HC04 is integrated and verified, respecting the same cap. HC10 integration rehearsal -> HC11 legacy deletion -> HC12 independent final acceptance are sequential gates.

You own shared router/AppState, command/posting boundary, global registry, migrations/IDs, API-client exports, CI, manifests and lockfiles. Workers submit small shared-surface patches; integrate them serially. Do not run concurrent Cargo processes in the same target directory. Use CARGO_INCREMENTAL=0 and retain shared target configuration/slim profiles.

## Deliver the actual target

- Enforce capability and mandatory operation claims/approvals at the public service boundary. Resolved membership is not permission. Preserve narrowly scoped internal invoice/payment posting authority.
- Make PRIMARY/SECONDARY dispatch explicit. Close every period bypass. Fail closed on legacy writes to activated tenants while callers are migrated.
- Reuse the proven event append/UoW, but remove normal-runtime dependence on old financial projections and writers. Canonical reports must not fall back to old balances.
- Mount typed `/api/v2/finance/*` adapters over existing accepted services. Expose complete public journeys, work items, previews/approvals, evidence, command outcomes, stable errors/IDs and truthful capabilities. No arbitrary SQL or generic unchecked command API.
- Ship real hosted and local worker lifecycles; test documented processes instead of manually draining queues from tests.
- Make the actual model-visible registry, MCP, manual tools and scheduled agents share capability/policy/approval paths. Keep durable run/transcript/cancellation/memory behavior; retire obsolete financial tool dispatch.
- Migrate every supported web/mobile/desktop/local/client/test/sample caller through the shared REST/TanStack contracts. Preserve current UI; no Relay or framework rewrite. Read current SDK 57-specific official Expo docs before changing mobile APIs. Keep EAS signing/build ownership.
- Implement a resumable operator-only migration with coherent backup/restore, source watermarks, old-binary/worker DB fencing, deterministic replay, exact financial reconciliation, bound activation approval, and no external effects during replay. Preserve historical source IDs, receipts, provider keys and audit.
- Rehearse cutover for fresh, legacy-only, partially migrated, already-canonical, pooled, silo and supported local fixtures. A maintenance window is acceptable; indefinite dual-write/fallback is not.
- Port useful legacy assertions, then DELETE obsolete source/routes/GraphQL financial resolvers/clients/dependencies/configs/flags. Keep historical migrations and data-only audit/replay fixtures clearly archived. Do not drop canonical account master tables or retained financial data merely because names are old.
- Re-run all blocking cases on the final cleaned executable, including every accepted original module at its stated maturity. Sandbox/unsupported providers stay truthfully disabled; don't use that exception to skip accepted features.

## Stop conditions

Stop the affected lane and record BLOCKED for unexplained financial differences, missing historical source, cross-tenant access, duplicate effects, uncertain provider outcomes, missing required infrastructure, unresolved schema/contract conflict, or unapproved destructive production action. Continue independent safe work only where dependencies permit. Never reset a production database, regenerate history, weaken tests, mark a skipped suite green, activate real payments, restore away acknowledged canonical writes, or re-enable the old writer to make a test pass.

The owner has authorized implementation and cleanup planning, not automatic production cutover, merge, publication or data deletion. Operator approval must bind the exact deployment/migration/backup evidence. Do not claim an actual production deployment occurred without performing and verifying the authorized operation.

## Reporting and final PR

Each task PR states findings covered, exact files, migrations, tests/commands/counts, evidence paths, integrated SHA and remaining blockers. Update tasks.json only with real state. Keep the user informed of major findings and completed gates without claiming future background work.

Final delivery includes: final source SHA; all ten LM-PAR dispositions; HC-T01..HC-T27 evidence and original-domain coverage; retirement manifest with zero unresolved runtime deletions; supported-client build evidence; real worker and migration/restore results; measured performance; operator runbook; breaking API/upgrade notes; and independent review.

Do not stop at a facade, a compile, a low-level tool demo or library tests. Done means one canonical finance runtime, migrated callers/history, no selectable obsolete implementation, and passing final acceptance on the actual cleaned build.
