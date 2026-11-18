# ADR-0010: Finance-only runtime and hard cutover

Date: 5 October 2026.
Status: owner-directed decision; implemented. All 14 tasks (HC00 to HC13) in [tasks.json](../hard-cutover/tasks.json) are `merged_verified` (checked 18 November 2026). Eight documentation-drift findings (F-1 to F-8) remain recorded in the final acceptance evidence.
Supersedes: indefinite legacy financial transport/runtime compatibility in ADR-0008 and earlier handoffs; the requirement in ADR-0003 to maintain a live legacy primary projection after all callers have migrated. Other invariants remain unchanged.

## Context

The code-parity review of d0452d8 found real finance-domain implementation but split execution paths: legacy posting bypasses canonical periods/books, public posting does not require its operation capability, generic posting can cross book semantics, the planned finance HTTP surface is unmounted, the real AI registry excludes SME tools, and finance workers are not hosted by the inspected production entrypoint. CI is narrower than the finance DB acceptance suite.

The owner explicitly requested posting that review with fix instructions and a hard migration to new architecture/modules, cleaning the old implementation so there is no confusion. See [the evidence-pinned review](../hard-cutover/REVIEW.md).

## Decision

1. One canonical normal-runtime finance command/read architecture, based on the implemented Finance OS modules and proven shared primitives. All transports, tools, jobs and clients converge on it. One event-sourced accounting truth; no parallel financial writer or hidden legacy read fallback.
2. Enforce operation capability/claim/approval, tenant/entity/book, period, exact-money, idempotency and primary/secondary invariants at the canonical boundary. Do not merely protect one HTTP route.
3. Migrate every supported financial client and complete real API/worker/Copilot integration. Existing frontend frameworks and shared REST/TanStack caching stay; this is not a Relay, UI or microservice rewrite.
4. Use a bounded migration/rehearsal phase ending in a hard runtime cutover. A maintenance window and fail-closed unmigrated state are acceptable. Indefinite dual-write operation is not.
5. Remove legacy financial REST/GraphQL handlers, duplicate accounting services/projectors/reports, obsolete financial tool/agent dispatch, old client trees, dependencies, fallback flags and stale documentation after their callers/assertions are ported and cutover rehearsal passes.
6. Temporary transport-only adapters may exist solely before their named retirement gate. No such adapter or switchable legacy engine remains in the final build. Healthy media/auth/tenant/durable-run/SSE interfaces need not change merely because their URL version is old.
7. Preserve posted events, immutable financial/audit evidence, stable IDs, historical financial meaning, receipt/provider dedupe, canonical master data/FKs and applied migrations. Old event decoders belong only to the controlled upgrade/replay path. Data-only history is not a competing architecture.
8. Rehearse backup/restore, checkpoint/resume, old-process fencing, exact reconciliation and activation-bound watermarks. After canonical writes or external effects, never restore/re-enable an old engine in a way that loses acknowledged work; halt and perform reviewed lossless/forward recovery.
9. Gate final release on real PostgreSQL, mounted APIs, documented worker processes, all supported clients, migration/restore, full accepted-domain coverage and independent review of the cleaned executable. Task labels and a planning validator are not execution evidence.

## Consequences

This is a breaking financial API/runtime migration. Supported callers migrate together; stale financial clients fail explicitly. Original legacy wire fixtures become historical or have their financial assertions ported; they are not preserved by keeping an obsolete live implementation. Do not rewrite applied migrations, drop retained source data or duplicate an economic event to simplify migration. A still-used account master is not a disposable old projection.

Schema contraction of a proven derived obsolete projection is separate from source-code retirement and requires dependency, retention and restore approval. Migration history and read-only audit/replay records may remain clearly archived. Unsupported providers/accounting profiles retain truthful disabled maturity; accepted features must not be silently narrowed to library-only scope.

The decision authorizes the engineering direction. This documentation PR does not itself change production code, run a deployment migration, approve live money, merge, publish, or delete financial data.

## Execution authority

[HANDOFF.md](../hard-cutover/HANDOFF.md) defines the work. [tasks.json](../hard-cutover/tasks.json) is the sole hard-cutover state ledger. [ACCEPTANCE.md](../hard-cutover/ACCEPTANCE.md) defines final proof; [KICKOFF.md](../hard-cutover/KICKOFF.md) starts the agent. Read the current Finance OS [index](../README.md) before historical plans.
