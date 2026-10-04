# Finance OS hard cutover — implementation handoff

Status: owner-directed implementation specification; **not implemented by the review PR**.
Date: 5 October 2026. Audited baseline: `d0452d80c174571f6f34dd6354b1741764e8f8f9`.

Read [REVIEW.md](REVIEW.md), [ADR-0010](../adr/0010-finance-only-hard-cutover.md), [ACCEPTANCE.md](ACCEPTANCE.md), and [tasks.json](tasks.json). Start with [KICKOFF.md](KICKOFF.md).

## 1. Decision and precedence

The owner explicitly requested a hard migration to the new architecture/modules and cleanup of the old implementation. Final state is **one executable finance architecture**, not old accounting plus Finance OS indefinitely bridged together.

This directive supersedes earlier requirements to retain legacy financial REST/GraphQL writers, duplicate financial projections, Next.js/urql implementation trees, and old financial tool paths indefinitely. It does NOT supersede exact money, event preservation, tenancy, auditability, approval integrity, replay/idempotency, or safe migration requirements. The original handoff remains the behavioral specification for accepted domains except where this document explicitly changes compatibility/cutover strategy.

A version number or old directory name does not alone make a component obsolete. Keep working authentication, tenant routing, media, tax calculation, durable run/SSE infrastructure, and shared primitives when they already satisfy the target contract. Remove their obsolete financial dispatches, not unrelated working features. This is not permission to rewrite the whole monorepo or change frontend frameworks.

No production reset, force push, automatic merge, live money activation, destructive data purge, or production cutover is authorized by this documentation PR. Implementation and rehearsal use isolated environments. Applying a real deployment cutover requires the operator's recorded approval of the exact source, migration plan, backup, and verification evidence.

## 2. Target architecture

```text
Supported web/mobile/desktop/local clients + MCP + interactive/scheduled Copilot
    -> typed adapters and one executable capability registry
    -> trusted server-resolved tenant/entity/book/principal context
    -> typed finance command or read service
    -> operation capability + policy + required bound approval/claim
    -> finance::commands single tenant UoW
    -> period guards + ordered business locks + canonical event append
    -> canonical book/subledger projections + receipt/effects/audit/outbox
    -> public result and stable command/effect identities

Committed jobs/outbox/inbox/effects
    -> supervised worker host -> short leased claim transaction
    -> external work outside financial transaction
    -> fenced finalization / durable unknown-outcome reconciliation
```

There must be no second financial writer, second balance authority, client-side posting logic, agent-only bypass, arbitrary SQL tool, or legacy fallback on an error. A canonical service may have multiple typed transports, but all converge before policy and financial effects.

Preserve one event-sourced accounting truth. Book/subledger read models are projections, not independent ledgers. PRIMARY and SECONDARY semantics are explicit. Reports read canonical book-scoped projections. Cross-entity work retains separate authorized tenant transactions/sagas; do not introduce distributed data-plane transactions.

### Final compatibility policy

- New finance-domain operations live under `/api/v2/finance/*` and the shared client contracts.
- Migrate every shipped financial caller before removing its old contract. Old financial routes/fields/tool names then disappear or return an explicit retirement/upgrade-required error with **no dispatch**.
- A brief transition adapter may translate an old request into the canonical operation only. Record it in the retirement manifest with owner, tests, removal task, and cutover milestone. It must not preserve legacy business logic or dual writes.
- Do not release the final target with compatibility flags, old writable views, legacy command handlers, or dormant selectable implementations.
- Healthy nonfinancial endpoints and the existing durable conversation/SSE API may retain their current URL version. Do not delete `/api/v1/*` wholesale merely because it says v1.
- Retire legacy financial GraphQL resolvers and their frozen wire contract after callers/tests are ported. Preserve unrelated GraphQL functionality only if the caller inventory proves it is still required. Do not introduce Relay as a new migration within this task; current supported clients use the repository's shared REST/TanStack Query model.

## 3. Non-negotiable invariants

1. Monetary amounts use exact Decimal and existing currency/scale rules. No floats, fabricated balancing entries, changed historical amounts, or silent precision loss.
2. Posted events and financial/audit evidence retain identity, payload, dates, sequence/version semantics, and source lineage. Replay preserves economic meaning, not merely row counts.
3. Every new mutation is authorized for its operation. Resolved membership alone is insufficient. Required claim/approval checks cannot be omitted by passing None. Verify principal/entity/book/payload/policy/version/expiry bindings and current authority at the documented execution fence.
4. Internal posting authority is narrow and unforgeable outside the trusted domain boundary. An invoice-issue command may post its validated invoice journal without conferring manual-journal authority. Make low-level financial writers crate-private/sealed where practical; test forbidden dependency edges.
5. One tenant transaction commits event, projections, document transition, receipt, audit, and staged outbox together. Business failure rolls back business writes. Denial audit can be independently durable. No network call while holding financial locks.
6. Period and book-kind checks apply to all public writes, tools, workers, imported effects, corrections, and scheduled journals. No secondary-only change alters primary balances.
7. Retries retain source identity, operation idempotency, provider keys, and receipt/effect identities across migration. OUTCOME_UNKNOWN is not a failure or a permission to resend.
8. Replay/backfill cannot send mail, release payments, call models, run automations, or regenerate external effects. Migration authority is isolated from normal agent authority.
9. Cross-tenant/entity/book reads, caches, media/evidence references, and worker credentials never broaden access. Stable object IDs are identifiers, not authorization.
10. Missing capability, unknown outcome, unsupported profile, unavailable provider, and an unmigrated tenant are distinct truthful states. Never display a successful financial action for a placeholder or parked operation.

## 4. HC00: rebaseline and inventory before editing runtime

Fetch remote main, record the exact source and build identities, inspect open work, read actual code, and rerun appropriate baseline suites. The audit is a pinned snapshot, not proof that HEAD is unchanged forever. A moved HEAD requires a finding-by-finding delta assessment.

Create versioned, reviewable manifests under this directory (new implementation artifacts, not claims supplied by this PR):

- `inventory.json`: every financial write/read entrypoint, route, resolver, MCP/tool, worker/schedule, CLI, local/desktop bootstrap, and shipped client caller; its current and target path; authorization, projection, tests, and maturity.
- `retirement-manifest.json`: each path/symbol/route/table/config/dependency to KEEP, MOVE, REPLACE, MIGRATION_ONLY, ARCHIVE_READ_ONLY, or DELETE; exact replacement, inbound callers, data/FK/trigger dependencies, tests to port, risk, owner, and removal gate.
- `coverage.json`: all ten LM-PAR findings, HC acceptance IDs, original accepted domain requirements, executable tests, execution mode, and evidence paths. Historical task labels do not close new work.
- `cutover-plan.json`: tenant/entity routing and schema versions, supported upgrade sources, checkpoints, writer/worker fencing, manifests/checksums, per-domain reconciliation, approval and backup references, application compatibility, and failure recovery.

Names above are deliverables to create, not assumed existing runtime features. Validate their schemas and references. Use generated reports instead of maintaining contradictory duplicate task states. `tasks.json` is the sole state ledger for this hard-cutover program; the existing Finance OS migration-ID register remains the sole allocator for new migration IDs.

Inventory the original accepted breadth: identity/books/periods, command/jobs/evidence/workflow/migration, commercial/AR/AP/payments, banking/reconciliation, expenses/procurement/inventory/projects, FX/multi-book/assets/revenue/intercompany/consolidation/close, controls/treasury/temporal/simulation/extensions, and Copilot. No accepting just two SME journeys while silently discarding already-accepted enterprise scope. Unsupported/live-provider profiles remain explicitly gated rather than falsely implemented.

## 5. HC01–HC03: fix the shared boundary and canonical storage first

### HC01 — enforce real verification infrastructure

Build the mounted-server and real-PostgreSQL regression harness before enabling new paths. CI must fail when DB/Docker is unavailable or required tests skip; `SKIP_DOCKER_TESTS=0` is not safe because some helpers test presence. Assert counts and infrastructure, not only process exit code.

Gate default core, separate tests-container, mounted API/CORS, worker-process recovery, schema/upgrade/replay, and all changed clients. Include finite test/job timeouts and cancellation. Never run simultaneous Cargo commands in the same shared target directory. Preserve existing pinned toolchain, shared target configuration, and slim build profiles.

Verify every publication workflow, including desktop release and the committed Linux artifact, depends on the same accepted source. The documentation PR does not change or claim those workflows already pass.

### HC02 — operation authority, periods, and book isolation

Close LM-PAR-01/02/03 at the service boundary, not just HTTP middleware. Explicitly map each operation to capability, mode, required claim/approval, source version, and permitted internal effects. Make manual journal posting require the appropriate capability. Require claims for critical operations by server policy; compare accepted claim bindings with the actual invocation.

Keep PRIMARY and SECONDARY plans distinct. Reject a generic PRIMARY helper receiving a secondary book. Validate current account state, dimensions, currency, and book ownership under appropriate locks. Establish one documented lock order and prove post-versus-close and concurrent allocation behavior without sleeps or relaxed assertions.

Immediately fail closed on legacy writes for any tenant that is already using activated canonical books until that caller is migrated or temporarily adapted safely. Do not leave a known bypass active while building replacement UI.

### HC03 — remove runtime dependency on legacy financial projections

Refactor rather than rewrite the proven event append and transaction machinery. Preserve the correct parts of `ledger::commit`, but make all normal callers enter through typed finance commands. Separate event append from the unconditional legacy projector. Reject unmapped new commands instead of reporting success for recorded-but-unprojected unknown operations.

Make the canonical posting dispatcher own primary/secondary journal creation, projections, and replay semantics. Move/reuse low-level primitives in one clearly named internal location. Do not keep two copies for old/new callers. Reports and balances must read canonical book-scoped data; no hidden fallback to `projected_ledger_entries` or an old current_balance cache.

Distinguish a legacy projection from a still-canonical account master. For example, `chart_of_accounts` is referenced by current finance FKs: do NOT drop it simply because its name predates Finance OS. Decide table/column disposition from actual dependencies. Preserve or safely migrate account IDs and FK relationships before removing obsolete balance columns.

Historical event types remain readable by versioned migration/replay decoders. They do not justify a legacy posting API. Offline upgrade code may be compiled as an explicitly separate migration tool/feature, never mounted as a normal financial writer. Applied migration semantics and SQL remain immutable; preserve any SQL files referenced by historical migrations even when removing runtime code. Prefer a byte-verified migration-only archive over deleting dependencies of old revisions.

## 6. HC04–HC07: connect the accepted application

### HC04 — typed finance API and read models

Implement explicit adapters for entities/books/periods, accounts, parties/catalog, document lifecycle, AR/AP, recording/allocating/correcting payments, banking/reconciliation, work items, previews/approvals, evidence, command outcomes, reports, and truthful capability maturity. Then cover every other accepted module from the inventory at its agreed maturity; no unbounded generic executor as a substitute.

Validate request schemas, exact monetary strings, limits, versions, and idempotency keys. Scope comes from authenticated selection resolved server-side, never client SQL/DSNs. Return stable IDs, error codes/reasons/next actions, allowed actions, unavailable reasons, pagination/cursors, and receipt/effect references. Public reads must agree with committed canonical state and declared freshness/watermarks.

Use the shared `packages/api-client`, not per-app fetch implementations. Generate or mechanically test request/response types and exported operations. Cap pagination and batch sizes; deterministic ordering is mandatory. Establish command-result recovery for disconnects; the UI must not generate a new idempotency key just because the first response timed out.

### HC05 — real worker hosting

Ship an explicit supervised worker process/mode and documented deployment topology. Register actual jobs, outbox delivery, inbox processing, effect reconciliation, due schedules, and supported automation handlers. Define local/desktop lifecycle as well as hosted operation; do not leave local queues inert.

Use short claim transactions with leases/heartbeats/fencing, per-tenant bounds and fair scheduling, fresh service-principal authority, graceful shutdown and actionable dead letters. Cover all supported accepted handler types. Unknown versions and disabled providers park truthfully. Readiness includes worker heartbeat/schema compatibility; HTTP health alone is not finance readiness.

### HC06 — actual interactive, MCP, and scheduled AI integration

Keep durable conversations, messages, runs, events, cancellation, budgets, tool receipts, and resumability. Replace obsolete financial registry/dispatch and approval duplication with canonical capability and workflow paths. Discovery, advertised model tools, MCP schemas, manual invocation, and scheduled profiles must agree.

Ask/Analyze are read-only. Act proposes a typed preview; approval binds the exact current plan, source versions, beneficiary, and policy before execution. Re-resolve authority at execution/retry. Prompt/document content is untrusted data and cannot widen tools, permissions, connections, or principal identity.

Retain tenant/entity/principal-scoped durable memory with provenance, freshness and deletion/retention behavior; don't merge private agent memory into public financial facts. Do not create a parallel memory/cache store merely to bypass existing grounding. Test model-visible tools using a deterministic provider inside the real run engine, not only direct service calls. Mock/sandbox verification must be labeled as such.

### HC07 — every supported client and transport

Migrate web, Expo mobile, desktop/local, MCP consumers, tests, samples, and administrative callers identified in the inventory. Preserve current UI behavior while moving finance data/actions; no visual redesign is required. Preserve the current shared REST/TanStack Query architecture and tenant/entity/book-scoped keys. No new Relay/TanStack/REST shadow cache or framework migration.

Carry exact money, expected versions, persistent idempotency keys, receipt-based status recovery, structured errors, evidence links, and allowed actions into clients. Cancel requests/SSE and clear scoped caches on tenant/book/auth changes. Keep the drawer/navigation work already shipped.

For Expo SDK 57 code, read the installed SDK-specific official documentation before changing Expo UI/navigation APIs. Do not guess APIs, use SDK 58-only features, or introduce deprecated React Native wrappers. Keep native build/signing under the existing EAS setup.

Fix CORS with approved origins and the actual used custom headers/methods; exercise browser preflight and Last-Event-ID reconnect. Move useful assertions from retained Next.js/urql tests to the active stack before deleting the legacy trees/dependencies. Historical fixtures can remain data-only, visibly archived, not a second runnable frontend.

## 7. HC08: hard data migration and cutover protocol

### Meaning of hard migration

This is a staged engineering effort ending in a single hard runtime cutover, not permission for a blind database reset. A maintenance window is preferable to indefinite dual-write complexity. Per-tenant migration status can exist while upgrades are controlled, but an unmigrated tenant is not served by a fallback legacy financial engine in the final release.

Implement an operator-only resumable tool using the existing safe migration kernel. Ordinary owners may inspect authorized status; agents and tenants cannot invoke arbitrary migration code or cross-tenant batch controls. Back up catalog, each tenant plane, documents/media, and necessary configuration/key references as a coherent recovery set. Keep secrets out of manifests and logs. Rehearse restoration, not just backup creation.

Suggested target state machine, to be made explicit in code:

```text
DISCOVERED -> PREFLIGHTED -> QUIESCED -> BACKFILLED -> VERIFIED
           -> APPROVED_FOR_CUTOVER -> CANONICAL_ACTIVE
Failures -> BLOCKED with durable checkpoint and diagnostic evidence
```

Map this onto existing migration states with an explicit versioned transition specification; do not casually rename persisted enums or overwrite old operations. An activation flag alone is not proof that workers, writers, schemas, and clients switched safely.

### Required sequence per deployment/tenant

1. **Preflight:** verify catalog/tenant binding, supported schema and source versions, storage capacity, historical event completeness, required account/book/rate identities, open commands/jobs, media integrity, and restore evidence. Build a dry-run diff with exact expected transformations and unsupported records. Missing information becomes NEEDS_REVIEW/BLOCKED, not invented history.
2. **Quiesce and fence:** close all financial ingress, including REST/GraphQL, MCP, Copilot, local/desktop processes, workers, schedules and callbacks. Drain or durably checkpoint accepted work. Enforce the fence at authoritative DB/command/worker boundaries, not only a UI flag. Invalidate or stop old binaries/credentials; a process that ignores a new flag must still be unable to write. Record final source watermarks after outstanding transactions finish.
3. **Handle external work:** reconcile submitted/unknown provider effects before any automated resend. Preserve keys and receipts. For incoming webhooks during maintenance, use a separately durable quarantined inbox with no financial dispatch or return a retryable non-success response; never acknowledge data that was not durably accepted. Account for callbacks arriving after activation.
4. **Backfill deterministically:** transform historical sources into canonical projections without appending a second economic event for already-posted activity. Reuse stable source-to-target mappings, command receipts, idempotency namespaces and all external-source identities. Handle tenants already partially/full migrated; don't run a full duplicate backfill over current book journals. Batch with durable checksums/checkpoints and a migration-only restricted principal; a crash/retry must converge.
5. **Reconcile:** compare event identities/payload fingerprints and exact financial totals by entity/book/account/currency/date/period. Verify AR/AP residuals, allocations, unapplied cash/advances, bank/reconciliation state, inventory quantity/value, FX/rates, schedules, multi-book separation, intercompany/consolidation manifests, evidence/media links, and command/external-effect dedupe. Compare audit lineage and permitted historical unavailable values; no balancing plugs to manufacture PASS.
6. **Approve:** bind operator approval to the exact source watermark, migration plan/hash, schema/build IDs, and PASS evidence. Changed input invalidates approval. Activation is serialized with the write fence. Catalog and tenant transitions use a resumable fail-closed protocol; no assumption of atomic commits across databases.
7. **Activate:** deploy only the canonical-compatible runtime/clients/workers. Open financial writes only after schema/architecture epoch, supported client version, book state and verified migration match. Fresh tenants provision canonical state directly. Old clients/binaries get upgrade-required/retired errors, never an automatic old-engine fallback.
8. **Verify after activation:** execute non-destructive reads and approved sandbox rehearsal writes; check worker progress, cache/SSE scoping, receipt recovery, report agreement and negative retired-route tests. Record the exact deployment/tenant evidence. Do not run real payments merely as a smoke test.

### Recovery and irreversible boundaries

Before canonical activation/new writes, a coordinated restore of the quiesced complete recovery set may be allowed after verification. Once new canonical writes or real external effects exist, do not roll application code or DB back to the old writer and lose acknowledged work. Halt affected writes, preserve receipts, reconcile external outcomes, and forward-fix or use a separately reviewed lossless recovery plan. Database restore does not undo a bank payment.

No `TRUNCATE`, destructive down migration, deleting posted events, resetting migration histories, regenerating historical UUIDs, or clearing idempotency receipts as a shortcut. The migration must preserve old operation receipts sufficiently to prevent duplicate effects from late retries, even when those old routes are retired.

### Physical cleanup versus runtime cleanup

Delete obsolete source code, routes, configs, dependencies and compiled artifacts after the tests/callers are ported and rehearsal passes. Historical migration SQL, replay input fixtures, posted data, and audit records are not executable alternatives and may remain explicitly archived/read-only. For an obsolete database projection, first remove every live reader/writer and revoke writes. A later additive contraction may drop only a proven derived/rebuildable object under an approved retention/dependency/restore plan. Do not drop retained source or canonical master data to make the schema look cleaner.

## 8. HC09–HC12: performance, rehearsal, deletion, independent signoff

### HC09 — measured query optimization

Resolve accounts in bounded bulk operations; lock in stable order and validate current state while protected. Bulk journal lines only when transaction, exact-money, event/effect identity, and error semantics stay unchanged. Establish baseline and target query counts, plans, lock waits, latency, and transaction durations for 2/100/500-line journals, concurrency, reports and large tenant isolation. Report measurements and environment; never invent percentages.

### HC10 — integration and cutover rehearsal

One controller assembles API, worker, agent, clients and migrator into the documented production/local packages. Rehearse legacy-only, partially migrated and already-canonical fixtures; pooled, silo and supported local storage; restart at every boundary. Prove the complete accepted domain inventory has an accessible public path or its original explicit unsupported status. There must be no remaining accepted feature that only tests can invoke.

A passing rehearsal on the integrated branch is a prerequisite to deleting the old implementation. A production release remains blocked until deletion and independent final verification also pass.

### HC11 — delete obsolete implementation, not just hide it

Execute the retirement manifest and port assertion coverage first. Remove old financial services/writers, duplicate projectors and reports, obsolete GraphQL resolvers/tool names, pseudo-agent dispatch, legacy Next.js/urql execution trees, unused dependencies/lockfile entries, fallback flags, stale launch configurations, examples and parallel docs. Scope deletions by actual caller/dependency evidence, not a directory-wide guess.

Delete transitional adapters from the final build. Historical decoders belong only to the separately scoped upgrade tool. Use static dependency/import checks plus runtime retired-route and direct-writer tests. No `allow(dead_code)` burial, unexporting while leaving a selectable implementation, skipped goldens, or dummy wrappers satisfying name-based checks.

Archive superseded plans as history and update AGENTS/PRD/API/setup/client/operator docs to one current source of truth. Preserve previous test evidence honestly. Release notes must describe the breaking financial API change, minimum compatible client/runtime, supported upgrade procedure, maintenance requirement and disabled providers. Do not claim the deletion is complete with an open DELETE item in the manifest.

### HC12 — independent acceptance and release review

A reviewer who did not implement the kernel/cutover re-runs all blocking suites against the final cleaned executable and exact source SHA. Review coverage, negative paths, tenant confinement, bootstrap/upgrade/replay/restore, runtime worker operation, AI tools, changed-client packaging, static retirement checks, benchmarks and all original accepted domains. A compile or library-only test does not satisfy a public journey.

Report PASS/FAIL/BLOCKED per acceptance ID and each review finding. No unresolved P1, silent required skip, unclassified migration row, duplicate balance authority, hidden old writer, or unsupported-provider success claim is allowed. Missing infrastructure or operator approval means BLOCKED, never a fabricated PASS.

The implementation PR may be ready for review after these engineering gates; that is not automatic permission to deploy, publish, activate live money, or merge.

## 9. Orchestration and dependencies

One controller owns integration. At most four implementation lanes run concurrently, each with a separate worktree/branch and disjoint allowed paths. No two Cargo processes share a target concurrently. Workers submit shared-surface patches; only the controller integrates router/AppState, core command/posting boundaries, schema/migration registration, global tool registry, shared client exports, CI, package manifests and lockfiles.

Use a new integration branch from current main, not a stale completed Finance OS branch. Task branches target that integration branch; dependencies count only after their code is integrated and independently verified there. Workers may research a blocked task but may not implement against speculative unmerged contracts.

| Task | Work | Depends on |
|---|---|---|
| HC00 | Rebaseline, inventory, contracts and retirement manifest | none |
| HC01 | Real-DB/mounted/runtime CI harness and fail-closed gates | HC00 |
| HC02 | Authorization, period fencing, primary/secondary isolation | HC01 |
| HC03 | Canonical event/projection boundary and historical replay | HC02 |
| HC04 | Typed v2 finance API and canonical public reads | HC03 |
| HC05 | Production and local worker host | HC03 |
| HC06 | Actual Copilot/MCP/automation capability integration | HC04 |
| HC07 | All active clients, CORS/SSE and assertion porting | HC04 |
| HC08 | Operator migration, fencing, reconciliation and restore | HC03 |
| HC09 | Measured bulk/query optimization without invariant changes | HC03 |
| HC10 | Integrated cutover rehearsal across accepted scope | HC04, HC05, HC06, HC07, HC08, HC09 |
| HC11 | Legacy deletion, dependency cleanup, current documentation | HC10 |
| HC12 | Independent final acceptance and release review | HC11 |

HC00–HC03 are deliberately sequential because they change shared financial authority. After HC03, HC04/HC05/HC08/HC09 may run concurrently with controlled shared edits. HC06/HC07 become eligible after HC04, subject to the same four-lane limit. HC10–HC12 are sequential gates. Do not begin bulk deletion early just to reduce code count.

Each task commit/PR must identify paths, acceptance IDs, exact commands and counts, integrated SHA, migration effects, remaining blockers, and evidence. Only the controller updates `tasks.json`; only verified dependencies unlock implementation. Keep no second mutable Markdown task ledger.

## 10. Completion contract

Done means the new architecture is the only normal financial runtime, every supported caller has migrated, accepted domain behavior is reachable and tested, history and external identity survive upgrade, the workers run in real packages, the AI sees actual permitted tools, legacy code is removed, and the independent final acceptance passes on the cleaned build. It does not mean renaming folders, marking old tasks complete, or adding a facade while continuing to write old balances.
