# LedgerMind Finance OS — Backend Implementation Handoff (SUPERSEDED)

> **Superseded 2026-10-05 by `hard-cutover/HANDOFF.md` + ADR-0010.** This is
> the historical handoff of the earlier implementation wave; its compatibility
> and indefinite-retention rules apply only where they do not conflict with
> the hard cutover to one canonical finance runtime.

**Version:** 1.0.0  
**Prepared:** 2 October 2026  
**Repository:** `Beyon-Digital/LedgerMind`  
**Re-verified baseline:** `main` at `3e031d4e51cb1d385507b9aae432dee98e39c5ec`  
**Scope:** backend, migrations, workers, contracts, shared API-client types, tests, operational readiness.  
**Excluded:** visual redesign, screen implementation, a new mobile app, a Relay migration, production money movement, public release without authorization.

## Contents

- [0. Read this first](#0-read-this-first)
- [1. Current repository: what must be retained and what is missing](#1-current-repository-what-must-be-retained-and-what-is-missing)
- [2. Architectural decisions to lock before parallel implementation](#2-architectural-decisions-to-lock-before-parallel-implementation)
- [3. Program orchestration: who can work in parallel](#3-program-orchestration-who-can-work-in-parallel)
- [4. Cross-cutting safety invariants](#4-cross-cutting-safety-invariants)
- [5. Identity, organizations, books, fiscal context, and migration](#5-identity-organizations-books-fiscal-context-and-migration)
- [6. Shared command, posting, audit, and receipt kernel](#6-shared-command-posting-audit-and-receipt-kernel)
- [7. Durable jobs, integrations, inbox/outbox, and external effects](#7-durable-jobs-integrations-inboxoutbox-and-external-effects)
- [8. Authorization, approval policy, and the universal Task system](#8-authorization-approval-policy-and-the-universal-task-system)
- [9. Evidence, durable memory, provenance, and data retention](#9-evidence-durable-memory-provenance-and-data-retention)
- [10. Commercial foundation: parties, catalog, document lifecycle](#10-commercial-foundation-parties-catalog-document-lifecycle)
- [11. AR, AP, credits, receipts, payments, and allocation](#11-ar-ap-credits-receipts-payments-and-allocation)
- [12. Banking and universal reconciliation](#12-banking-and-universal-reconciliation)
- [13. Operations: expenses, procurement, inventory, projects, and recurring work](#13-operations-expenses-procurement-inventory-projects-and-recurring-work)
- [14. Enterprise accounting packages](#14-enterprise-accounting-packages)
- [15. Finance OS differentiators: implement as real bounded capabilities](#15-finance-os-differentiators-implement-as-real-bounded-capabilities)
- [16. Copilot integration: progressively register accepted domains](#16-copilot-integration-progressively-register-accepted-domains)
- [17. API and shared-client contract requirements](#17-api-and-shared-client-contract-requirements)
- [18. Migration and rollout procedure](#18-migration-and-rollout-procedure)
- [19. Security and operational guardrails](#19-security-and-operational-guardrails)
- [20. Performance, reliability, and measurement](#20-performance-reliability-and-measurement)
- [21. Proposed module ownership and internal contracts](#21-proposed-module-ownership-and-internal-contracts)
- [22. Verification, gates, and evidence](#22-verification-gates-and-evidence)
- [23. Final reporting and non-negotiable exclusions](#23-final-reporting-and-non-negotiable-exclusions)
- [24. Sources and implementation references](#24-sources-and-implementation-references)
- [25. Executable work packages and dependency order](#25-executable-work-packages-and-dependency-order)

## 0. Read this first

This is an implementation program, not permission to build every module simultaneously. Read this document, `execution-plan.json`, and `Acceptance_Test_Matrix.md` together. The manifest determines task dependencies and ownership. The document determines behavior and invariants. The test matrix determines evidence required for acceptance.

The first executable milestone is **a migrated, tenant-safe foundation**, followed by **one complete SME money-in/money-out/bank-reconciliation loop**. Advanced enterprise modules are later work packages behind explicit gates. Do not spend the first pass building every accounting standard, every connector, or a generic plugin platform.

The product goal is an extremely simple experience supported by a rigorous backend: **Home, Tasks, Money, Ask**. Users should not need accounting vocabulary to finish ordinary work. This does not mean guessing financial facts, silently approving money movement, or promising that errors are impossible. Deterministic validation, safe defaults, explicit consequences, evidence, and recoverable workflows are the mechanisms that reduce mistakes.

### 0.1 Authority and freshness

1. Re-fetch remote state before editing. The SHA above is an observed baseline, not a permanent HEAD.
2. Preserve root `AGENTS.md`, frozen compatibility contracts, tenant isolation, exact money, and the existing command gate.
3. Where this expansion intentionally changes product semantics, record a versioned architecture decision and additive contract. Do not quietly replace a protected behavior.
4. Code is evidence of implementation; comments, task checkboxes, PR descriptions, and existing screens are not proof of completeness.
5. Every new directory, type, endpoint, and table below is a **target design**, unless explicitly described as existing. Inspect before creating it; reuse equivalent current implementations.
6. This handoff was source-reviewed. No repository build, database migration, production change, or end-to-end test was executed while writing it. All implementation verification remains mandatory.

### 0.2 Delivery boundary

Proceed through backend stages only when their machine-checkable and review gates pass. Do not ask the product owner about routine naming, internal function organization, or low-risk implementation details. Use these defaults. Escalate only changes to accounting policy, tenant boundaries, destructive migration, public contracts, live payment authority, jurisdiction compliance, licensing, or production infrastructure. Continue unrelated unblocked work while one of those decisions is pending.

Production activation is distinct from code completion. A sandbox adapter, an unreviewed country pack, or a deterministic fake does not make a live capability available.

---

## 1. Current repository: what must be retained and what is missing

The baseline is the merge of PR #57. It includes the preceding backend/Copilot/query work and the web/mobile/shared-package work. Re-verified source anchors are in §24.

| Existing area | Retain | Expansion boundary |
|---|---|---|
| `apps/core` | Rust modular service; Axum, SeaORM, async-graphql, native ledger, dsir-backed Copilot | Extend modules; do not create an unrelated backend or revive gRPC |
| `ledger/command.rs`, `ledger/projections.rs` | One native accounting append/projection path; exact-money behavior; optimistic concurrency | Introduce book-aware posting through this authority, not direct writes from modules |
| `db/routing.rs` | Catalog-derived routing; pooled schema isolation and dedicated silo targets | Organization grouping must not remove financial-tenant isolation |
| `workspaces` | Provisioning, preferences, chart seeding, invitation acceptance | Current provisioning rejects an identity with an existing assignment and has owner-specific uniqueness assumptions; multi-company needs a forward migration and explicit new API |
| `accounting` and `tax` | Accounts, journals, reports, keyset ledger pages, exact tax computation, registration/pack machinery | Not yet full AR/AP, foreign-currency accounting, consolidation, or statutory filing |
| `contacts` | Actual customer/vendor reference data and existing IDs | Migrate to parties with multiple roles without inventing merges |
| `commercial_documents` | Preserve existing rows, numbers, IDs, and migration history | Current header-only scaffold is not a complete invoice/bill subledger |
| `copilot/conversations` | Durable runs/events, owner ACL, tool calls, approval claims, receipts, cancellation/recovery | Extend the same runtime; do not build specialist-agent backends independently |
| `copilot/tools.rs` | Semantic `EffectOutcome`; attempted dispatch is not committed success | Every new tool must preserve truthful success/failure/ambiguous outcomes |
| media/local/MCP | Vault, local storage, optional OCR, local runtime, scoped tool adapters | Evidence extraction and document capture are not autonomous posting |
| `packages/api-client` | Shared web/mobile wire contract and transport adapters | Add types/contracts without changing UI or creating another client stack |
| Active clients | Vite/React and Expo with REST/TanStack | Keep the frozen GraphQL surface; do not introduce Relay in this backend program |

**Do not revive previous PR tasks unnecessarily.** For example, `EffectOutcome` exists in current source; the old false-committed bug is a regression target, not a justification to rewrite the runtime again.

### 1.1 Concrete baseline checks before expansion

- Inspect `apps/core/src/lib.rs` CORS configuration. At the reviewed SHA its allowed headers omit `idempotency-key` and `last-event-id`; methods omit `PUT`, while preferences expose a PUT route. Add precise preflight coverage for the actual registered API. Allow only needed origins/methods/headers; no wildcard security shortcut.
- The tenant template currently registers migrations through `m20260929_000113_ai_execution_receipts`. **Do not assume 114 is free.** The integrator re-reads the current registry and allocates new IDs.
- `db::routing::with_tenant_connection` commits when the closure returns `Ok`. A nested ledger result with `success=false` must become a rollback-triggering domain error before a surrounding invoice/payment transaction can commit.
- Existing event-store execution identity is unique per recorded effect. One new business command can generate several book effects; do not reuse one execution identity for several independent event rows.
- Existing graph/schema golden fixtures are compatibility obligations, not a comprehensive model of the new product.
- Some container tests can skip when Docker is missing. A green exit with skipped DB proofs is **BLOCKED**, not PASS.
- Current source exposes a relatively small Copilot domain set. Contacts being implemented does not mean a contact tool is registered; a shell page does not mean the underlying domain exists.

### 1.2 Baseline evidence file

The controller creates `docs/finance-os/baseline.json` containing: observed HEAD; date; dirty-work summary without secrets; active branch/PR relationships; migration heads; runtime/dependency versions from lockfiles; discovered route list; current tables; implemented capabilities; test commands; executed/skipped/failed counts; and known gaps. Do not store credentials, customer data, DSNs, or private token values.

---

## 2. Architectural decisions to lock before parallel implementation

Record these as ADRs in task P01. They are the default design of this handoff. Deviations need an impact analysis and review, not an agent's silent preference.

### ADR-01: retain a modular monolith and explicit workers

Keep `apps/core`. Add bounded domain modules and a worker entrypoint using the same domain services. Do not create microservices, a second ledger, a second auth system, or a queue platform simply to distribute work between coding agents. Process separation for API and workers is acceptable; business semantics remain shared.

### ADR-02: organization is not a tenant-merge operation

**Initial invariant: one existing financial tenant maps to one legal entity.** An organization groups multiple legal entities, each retaining its own financial tenant and existing schema/silo route. A book belongs to one legal entity. Branches, locations, and cost centers live inside that entity.

This is deliberately conservative: existing tenant-scoped reads must never start returning multiple entities merely because a new `organization_id` was added. Do not place several legal entities into a legacy tenant schema in this program. That alternative requires a separate authorization and migration review of every read/write path.

Organization metadata and memberships live in the catalog. Entity financial records live in their tenant data plane. Organization membership is not automatic access to every entity. Group reporting receives explicit authorized entity sets and never silently expands them.

Local mode retains one automatically provisioned organization/entity/primary book. Do not remove offline/local operation or require a cloud account. Multi-entity local support can remain disabled until its own routing and migration proof exists.

### ADR-03: one accounting truth, versioned projections

Keep the immutable accounting event stream as the source of accounting truth. Add a **book-aware posting adapter** and versioned book read models. The existing ledger projection remains the primary-book compatibility projection; it is not an independent writable ledger.

Target read models are `book_journals`, `book_journal_lines`, and `book_account_balances`. Each is derived from the existing event stream plus deterministic, versioned legacy mappings. A new posting transaction must atomically write the event, canonical book projections, primary-book compatibility projection where applicable, business document transition, command receipt, audit outcome, and outbox rows.

Do not expose secondary-book posting until primary-book replay parity and book filtering are proven. Secondary-book-only adjustments must never alter legacy `chart_of_accounts.current_balance` or the primary legacy ledger response.

### ADR-04: contracts before modules, not all backend before feedback

Lock foundation contracts first. Implement a backend vertical slice, integration-test it, expose additive API/client types, and register capabilities only after acceptance. Do not wait for every enterprise feature before validating the basic invoice→payment→bank flow. The frontend redesign remains out of scope, but executable API journeys are required in each stage.

### ADR-05: deterministic financial logic; AI is a constrained caller

All totals, allocations, tax arithmetic, account mappings, currency conversion, posting eligibility, policy evaluation, and state transitions are deterministic domain code. AI can suggest, extract, explain, and propose; it cannot choose an authorization bypass, invent an exchange rate, rewrite history, or declare a provider payment successful.

### ADR-06: no global exactly-once claim

Database effects inside one transaction can be made idempotent and atomic. Delivery and distributed workers are at-least-once with durable deduplication. External effects can be ambiguous. Represent `OUTCOME_UNKNOWN`, preserve the execution identity, and reconcile instead of claiming exactly-once behavior across unrelated systems.

### ADR-07: data-plane transactions never span entity databases

There is no shared transaction between catalog and tenant storage or between two enterprise silos. Provisioning, intercompany, and consolidation use recorded workflows, idempotent steps, explicit partial states, and reconciliation. Never claim a two-entity transfer is atomic because two service calls succeeded in memory.

### ADR-08: new REST surface; old clients preserved

Use `/api/v2/finance/*` for the new entity/book-aware domain APIs. Keep existing `/api/v1/*`, `/graphql`, local endpoints, and protected realtime shapes functioning through compatibility adapters. Shared transport stays in `packages/api-client`; no new client-side cache implementation and no Relay migration.

### ADR-09: advanced scope is feature-gated, not faked

Implement primary book and functional-currency SME behavior first. Secondary books, full FX, consolidation, recognition policies, jurisdiction filing, external money movement, and arbitrary extension execution have separate acceptance/activation gates. A rejected `FEATURE_UNAVAILABLE` is preferable to an incomplete financial calculation.

---

## 3. Program orchestration: who can work in parallel

### 3.1 One controller, bounded workers

Use one integration controller and at most four implementation lanes by default. Independent review/testing can run in separate environments. If the execution harness has no subagents or worktrees, run the same dependency plan serially; do not invent parallel completion.

Each worker receives: task ID; exact base SHA; prerequisite evidence; contract version/hash; allowed paths; forbidden shared paths; migrations reserved for it; tests it must add; completion criteria; and escalation conditions. A worker may not start a dependent task because its prerequisite's code merely exists on another unmerged branch.

Task states:

`planned → ready → in_progress → review → merged_verified`

Additional states: `blocked`, `deferred`. Only `merged_verified` satisfies a dependency. A gate also needs explicit approval evidence. No percentages such as “90% done” satisfy dependencies.

### 3.2 Exclusive ownership

The controller/integrator alone edits these shared surfaces, after reviewing worker patches:

- `apps/core/src/lib.rs`, root API router registration, `AppState`, common config.
- Existing `ledger/command.rs`, `ledger/projections.rs`, `db/routing.rs`, shared auth boundary.
- Global/tenant migration registries and migration allocation manifest.
- `Cargo.toml`, Cargo lockfiles, root package manifests/lockfile, shared error vocabulary.
- Copilot global tool/capability registration and existing execution lifecycle tables.
- Shared API-client exports and OpenAPI/JSON Schema publication entrypoints.
- CI workflow registration and release configuration.

Domain workers own their module trees and domain tests. They can author migration proposals and registration fragments in their task area; the controller assigns and integrates actual migration files serially. Do not have four agents editing `api/mod.rs` or the same ledger file.

### 3.3 Parallel boundaries

| Stage | Work that may run together | Work that must wait or be serialized |
|---|---|---|
| Discovery | Source inventory, test inventory, docs inventory | Contract/ADR lock must precede new schema implementations |
| Foundation models | Catalog/entity module, book/calendar/value-type module, independent test harness | Trusted execution context waits for both model contracts |
| Foundation services | Posting projection work, jobs/outbox, evidence module after command kernel | Shared posting changes have one owner; workflow/approval integration waits for required services |
| Commercial | AR and AP adapters after shared document/totals/state contract | Do not duplicate invoice/bill engines; allocations wait for both |
| Banking | Import/parser work and pure matching engine can run independently | Reconciliation posting waits for imports plus payment/allocation APIs |
| Operations | Expenses, procurement, inventory, project/budget modules | Stock-to-bill matching waits for procurement and inventory; shared posting changes serialized |
| Enterprise | FX and scoped control-read work where manifest permits | Secondary books after FX; consolidation after intercompany + books; financial-policy activation after specialist review |
| Intelligence | Evidence search and deterministic controls can follow accepted sources | No tools for unfinished domains; simulations never write authoritative books |

The exact graph is in `execution-plan.json`; this table is explanatory, not an alternate schedule. Phase labels are not additional barriers. Once dependencies, reviews and resources permit work, prefer lower `scheduling_priority`. R01 is prioritized immediately after the SME gate so deployment/restore readiness does not wait for the enterprise backlog.

### 3.4 Resource and branch rules

- Separate worktree/branch per task. Never share dirty checkout state.
- Preserve unrelated work. No `reset --hard`, bulk branch deletion, production migration, or force-push to a shared branch without explicit authorization.
- Use one Cargo build/test process per shared target directory. Do not delete the repository's shared target configuration. Isolated runners may compile independently with explicit disk/RAM budgets.
- One migration applier per target database/schema. Integration tests use unique schemas/containers, not a common tenant fixture with concurrent mutation.
- Keep PRs reviewable by behavior: one receipt primitive, one migration bridge, one domain lifecycle. Do not submit the entire roadmap as a giant PR.
- An agent may open/update task PRs when its harness is authorized; merging protected branches or activating production remains an explicit permission boundary.

### 3.5 Change control

Contract changes carry `contract_version`, compatibility notes, dependent task IDs, and migration impact. The controller pauses affected workers, merges the contract update first, and requires those branches to rebase/revalidate. Do not let an AP worker improvise a second payment allocation shape because the AR shape is inconvenient.

### 3.6 Definition of merged_verified

A task is accepted only when its reviewed code is in the integration branch, named tests passed on that integrated SHA, migration/replay evidence is attached where relevant, no required suite skipped, and its API/state machine matches the locked contract. Evidence must identify actual commands and results; prose “all green” is insufficient.

---

## 4. Cross-cutting safety invariants

Assign stable requirement IDs `FIN-001` onward in the repository spec. The IDs below are normative even if implementation symbols differ.

1. **FIN-001 Tenant confinement:** every operation targets one server-resolved financial tenant; forged organization/entity/book IDs cannot change routing.
2. **FIN-002 Entity/book confinement:** all book/account/document/evidence references belong to the resolved entity and applicable book. A UUID is not authorization.
3. **FIN-003 Exact arithmetic:** money is decimal/string throughout. No `f32`, `f64`, JS Number conversion, silent parse-to-zero, or lossy overflow handling in financial paths.
4. **FIN-004 Balanced posting:** debits equal credits per journal and functional currency after explicit rounding rules. Never sum unlike currencies and call the result balanced.
5. **FIN-005 Atomic business effect:** document/subledger transition, ledger effects, receipt, audit outcome, and outbox either commit together or not at all within one tenant.
6. **FIN-006 Immutable posted facts:** posted journals/document snapshots/allocations are corrected by explicit reversals or superseding facts, not overwritten.
7. **FIN-007 Idempotent commands:** identical key+payload returns the existing authorized result; key reuse with different meaning returns conflict; concurrent duplicates have one durable effect.
8. **FIN-008 Fresh authorization:** critical effects revalidate current actor/service authority and approval constraints at the defined execution boundary; recovery cannot mint broad scopes.
9. **FIN-009 Approval integrity:** approved payload/version/amount/currency/payee/policy/book context is exactly the content executed. Material change invalidates approval.
10. **FIN-010 Period integrity:** every financial writer, including legacy/MCP/worker routes, enforces period state at commit using a shared lock protocol.
11. **FIN-011 Truthful outcomes:** attempted, approved, submitted, provider accepted, settled, failed, reversed, and unknown are different states.
12. **FIN-012 Durable workflow:** claims, leases, receipts, retries, approvals, and authoritative lifecycle events survive process loss.
13. **FIN-013 Read truthfulness:** no fabricated financial zeros or empty lists after backend failure; reports disclose scope, basis, currency, cutoff, and freshness.
14. **FIN-014 No double recognition:** invoice settlement does not recognize revenue again; bank match does not repost an already-recorded payment.
15. **FIN-015 Attributed evidence:** extraction suggestions, source versions, policy versions, user decisions, and final postings have traceable links and distinct trust levels.
16. **FIN-016 Migration preservation:** existing event bytes/IDs and protected response contracts remain intact; backfill is resumable and parity-checked.
17. **FIN-017 Limited automation:** the same policies and domain handlers apply to UI, REST, MCP, schedules, and AI. No privileged alternate posting path.
18. **FIN-018 Operational honesty:** skipped tests, unsupported profiles, stale connectors, and partial group state are visible, never presented as finished.

---

## 5. Identity, organizations, books, fiscal context, and migration

### 5.1 Catalog model

Proposed tables (names are a coordinated schema contract, not pre-existing tables):

| Table | Minimum fields and constraints |
|---|---|
| `organizations` | `id UUID PK`, name, lifecycle, version, created/updated UTC timestamps; soft archive only |
| `organization_memberships` | organization, canonical user ID, role binding, status, version; unique organization/user; no implicit entity finance access |
| `legal_entity_directory` | entity ID, organization ID, unique existing tenant ID, display name, status, provisioning workflow ID, config version; routing still resolves through existing tenant catalog |
| `entity_memberships` or compatible extension | entity/user or service principal, role bindings, status, authorization version; preserve existing `tenant_assignments` through explicit mapping |
| `provisioning_operations` | command/idempotency key, request digest, steps, state, resulting IDs, sanitized error; unique requester+operation+key |
| `service_principals` | tenant/entity scope, explicitly granted capabilities, credential reference, expiry/revocation; no stored cleartext credentials |

Use existing canonical identities. Do not create a second password table. Existing global catalog foreign keys and issuer binding stay authoritative. Authorization version changes must invalidate affected decisions; a routing TTL cache is not an authorization cache.

### 5.2 Tenant-local context

`legal_entity_profile` contains local immutable entity ID, display/legal details, functional currency, accounting timezone, country-pack/profile versions, primary book ID, version, and migration state. Cross-database entity-directory linkage is verified by provisioning/repair, not a fictional SQL FK across databases.

`books`: UUID, entity ID, code, kind, currency, lifecycle, accounting-policy version, valid dates, version. Exactly one active PRIMARY book per entity. Secondary kinds are disabled until E02 acceptance. Accounting adjustments are book-specific and never mutate another book indirectly.

`fiscal_years` and `fiscal_periods`: IDs, book ID, local start/end dates with half-open intervals, state, version, close operation references. Periods in a book cannot overlap. Use a database-enforced constraint where supported and tested; otherwise serialize calendar edits on a book/calendar guard row and prove concurrent overlap rejection. Do not silently require an unavailable extension in local deployments.

`dimension_definitions`, `dimension_values`, `dimension_sets`, `dimension_set_members`: typed dimension identity, effective dates, active state, stable canonical set digest. Constraints reject repeated definitions in a set, foreign-entity values, and invalid effective dates. Snapshot descriptions or retain historical labels so renaming a department does not reinterpret old reports.

### 5.3 Currency/value types

Define distinct newtypes for `Money`, `CurrencyCode`, `Quantity`, `UnitPrice`, `FxRate`, `Percentage`, and `AccountingDate`. A money object always includes currency. Preserve existing four-decimal Monetary_String serialization on old endpoints.

Target money columns remain `NUMERIC(28,4)` unless an approved precision ADR changes a new domain. Quantities and rates use separately specified decimal scales and checked operations; do not use money's scale for exchange rates merely for convenience. Specify the exact precision/scale in P01 and boundary tests. Proposed starting bounds: quantity/unit price up to 8 fractional places and FX rates up to 12, with bounded magnitudes checked before multiplication; implementation must prove intermediate arithmetic cannot overflow its Decimal representation. Reject unsupported magnitudes rather than silently round them.

Store source amount/currency, functional amount/currency, conversion direction, rate/value date/source/version, rounding mode, and rounding residual. Do not fetch a fresh rate during replay. External payment amounts convert to integer minor units only at the provider boundary using the configured currency metadata; reject inexact conversion that exceeds the approved rounding rule.

No automatic change of functional currency after first posting. A future change is a controlled migration/accounting event, not a preferences edit.

### 5.4 Fiscal state machine and lock protocol

States: `OPEN → SOFT_CLOSED → CLOSED → LOCKED`.

- OPEN permits authorized ordinary postings.
- SOFT_CLOSED permits only explicitly authorized adjustment commands with reason and approval; ordinary routes reject.
- CLOSED rejects new postings. Reopen is a separate privileged command with reason and policy authorization; it increments version and invalidates affected close/report results.
- LOCKED has no ordinary reopen endpoint. Correct in an open adjustment period; exceptional recovery is outside the normal application workflow.

Every posting locks applicable period rows `FOR SHARE` in stable book/period order, verifies state, and retains the locks through commit. Closing locks the same rows `FOR UPDATE` before changing state and retains them through commit. Do not use `FOR KEY SHARE` for this guard; do not check period state before acquiring the lock. Calendar edits use the book/calendar guard and the same ordering.

Closing cannot rely on a cached readiness percentage. Re-evaluate hard blockers and relevant versions while holding the commit gate. Period-close validation must not call an external network service inside the transaction.

### 5.5 Legacy tenant upgrade

For each existing tenant, assign one stable entity ID (legal metadata remains unverified until supplied), one organization grouping (default one organization for that tenant unless explicitly mapped), one PRIMARY book, and its currency/calendar/profile. Preserve original tenant IDs and routes. A user who belongs to several tenants keeps those permissions; grouping them does not expand access.

Backfill new entity/book read models from retained events/projections with a stable mapping manifest. Do not synthesize an arbitrary business history for incomplete legacy invoice headers. Classify each as: reconstructable, draft-only, already-accounted with provenance, or needs-review. Require reconciliation rather than double-posting an existing invoice.

Provisioning protocol: catalog operation recorded → tenant schema expanded → local context seeded → mapping verified → membership applied → entity activated. Each step retries with the same IDs. A half-created entity remains unavailable for financial writes and is repairable. No cross-database commit claim.

Remove the one-owner/one-request restriction only through reviewed forward catalog migration and a new explicit multi-entity creation command. Do not remove an index without preserving idempotency and membership rules.

---

## 6. Shared command, posting, audit, and receipt kernel

### 6.1 Typed execution context

Create a server-only `ResolvedExecutionContext` carrying canonical principal, tenant ID, legal entity ID, selected book scope, trusted routing target, correlation/causation IDs, authorization revision, and request channel. Financial code cannot construct it from arbitrary strings. The public transport cannot submit a schema name, DSN, owner ID, or asserted role list.

Transport authenticates and resolves identity/routing. Domain services additionally enforce resource scope and business authorization. Internal modules do not rely solely on an HTTP middleware check. Workers and MCP resolve constrained service/user contexts through the same policy boundary.

### 6.2 Command envelope

A new command carries:

- Server assigned `command_id`; stable caller idempotency key.
- Command type and contract version.
- Explicit entity/book references validated against execution context.
- Target resource/version or expected-version set for composite changes.
- Canonical typed payload and its deterministic digest.
- Source document/event references; correlation/causation.
- Optional bound approval ID and policy revision.
- No model-created execution scope or accepted schema name.

Digest canonicalization normalizes typed fields, object order, dates, exact decimal representation, optional defaults, and Unicode policy as specified in the contract. Hash the canonical business meaning, not arbitrary request JSON formatting. Include operation/resource/entity/book and provider destination where relevant.

### 6.3 Receipt tables and identities

`command_receipts`: command ID, operation, idempotency key, payload digest, requester, state, result/error, business IDs, effect IDs, created/completed timestamps. Uniqueness is tenant+operation+key within the resolved tenant boundary; cross-actor retries require authorized access to the original command and never leak its result.

`command_effects`: effect ID, command ID, effect kind, ordinal, target book/provider, request digest, outcome, result/receipt reference. Unique command+effect ordinal. Deterministic effect IDs derive from a stable command identity plus explicit effect key; use a reviewed UUIDv5/hash scheme, not a new random UUID on retry.

For a single accounting batch, prefer one ledger event with a versioned posting-batch payload; it can project several journals/books atomically. If a domain deliberately needs several ledger events, each gets a unique stable effect ID. The current event metadata `execution_id` uniqueness must not be violated by reusing one proposal ID for each book.

Existing `ai_executions` stays the Copilot orchestration receipt. Link it to command/effect receipts. It does not become a second authority for whether the underlying accounting effect committed.

### 6.4 Internal command transaction sequence

1. Authenticate; resolve trusted tenant/entity; validate request shape and size.
2. Start one tenant-local transaction through a tested unit-of-work adapter.
3. Resolve current authorization/approval fences required by the operation. Lock guards in the documented order.
4. Claim/read the idempotency receipt under its uniqueness constraint. Identical finished request returns its authorized result; different digest conflicts. Do not retry a different payload under the original key.
5. Acquire applicable period locks, business-resource locks, allocation/stock locks, and balance/head locks in globally documented stable order.
6. Re-read current state and validate versions, policy, ownership, limits, totals, evidence, and period.
7. Build a deterministic `PostingPlan` from the exact approved source version. A preview is not authority if inputs changed.
8. Invoke the internal ledger append/projection function with the **same transaction**. Do not call a public service that secretly starts another transaction.
9. Require semantic success. Convert `success=false` into the appropriate rollback-triggering domain error. `Ok(...)` from a wrapper is not proof of commit.
10. Write business state/event, journal/source relationships, receipt result, mandatory audit outcome, and outbox records in the same transaction.
11. Commit once. Only now return committed success and allow outbox dispatch.
12. On uncertain commit acknowledgement, resolve by stable receipt/effect identity from a new connection. Do not dispatch a new command or report definite failure without checking.

Mandatory audit intent can be recorded before an irreversible action, consistent with the existing gate. A successful outcome audit and financial effect must share transactional authority. A denied-attempt security log may persist independently; it must not masquerade as a successful financial audit.

### 6.5 Lock ordering and isolation

P01 records one lock-order policy used by all modules. Default order inside a tenant:

`authorization/operation fence → command receipt → sorted period guards → sorted business aggregates → sorted allocation/stock resources → sorted book heads/account balance rows`

Existing Copilot claim/cancel locks are acquired in their own short orchestration transaction; do not hold a session lock across a network call. Domain execution uses a scoped authorization claim that cannot be repurposed for another payload.

Cross-resource allocation, stock issue, close, and other invariant-sensitive writes use explicit locks and/or SERIALIZABLE with bounded whole-transaction retries. Return a structured retryable conflict after the configured retry budget. Do not retry only the last SQL statement of a failed transaction. No external effect inside a retried DB transaction.

Reports that run several dependent SELECTs use a consistent snapshot. Two reads in the same default READ COMMITTED transaction do not automatically share a snapshot. Use a single query or deliberate read-only REPEATABLE READ, and record the read cutoff. See official PostgreSQL/SeaORM references in §24.

### 6.6 New posting contract

`PostingPlan` includes source command/version, entity, policy version, accounting date, journal description, journals by book, exact lines, tax detail, dimension set IDs, reversal links, FX provenance, and evidence references. Validate before and again at execution boundary if mutable source references are used.

For every line require an existing active allowed account, one non-negative debit or credit side, valid currency and dimension set, and checked precision. Reject unknown new command types; do not let a new-domain command use the legacy behavior that records an unknown event without projections and then claims success.

`book_journal_lines` include source event ID, journal ID, stable line ordinal, account ID, book ID, accounting date, transaction/functional amounts and currencies, dimension set, tax snapshot link, and reversal relation. Posting identity is stable and independent of a display document number.

Book head/watermark: do not assume a PostgreSQL sequence's maximum equals a committed order. Use a transactional per-book head advanced while holding its guard, or another proven commit-aware snapshot scheme. Record the performance cost and benchmark hot books. Sequence rollback behavior and report reproducibility must be tested.

### 6.7 Reversal contract

A reversal names the original committed journal/effect, a permitted accounting date, reason, and expected version/state. Generate exact opposite approved effects, respecting original currencies/rates/dimensions. Do not re-price the original transaction using today's FX or tax rules. A correction can then post replacement facts separately. Double reversal and reversal of partially settled documents require domain-specific eligibility checks under lock.

A bookkeeping reversal does not cancel a bank transfer or undo an email. Those are separate compensating workflows with their own states.


## 7. Durable jobs, integrations, inbox/outbox, and external effects

### 7.1 Tables and transactional boundaries

`outbox_events`: immutable event ID, type/version, originating command/effect, entity, aggregate/version, payload or safe reference, occurred_at, available_at. The event is inserted with the business transaction. Delivery state can live in a separate mutable `outbox_deliveries` table so the original event does not change.

`inbox_messages`: connector/subscription ID, external event ID, received time, verified envelope hash, processing state and receipt. Unique connector+external event ID; payload-digest mismatch under an existing event ID is a security/error case, not an overwrite.

`jobs`: typed handler/version, input reference, due time, state, attempt count, owner lease, lease expiry, fencing generation, cancellation request, result/error, and dedupe key. Index ready jobs by state/due time and expired leases separately. Use bounded pages, fairness per tenant, and concurrency limits.

`external_effects`: stable execution key, connector, operation, immutable destination/payload digest, provider idempotency key, provider reference, state, attempt metadata, response evidence, last checked time, and reconciliation disposition.

A worker uses `FOR UPDATE SKIP LOCKED` only to claim eligible queue rows in a short transaction. It does not use skipped rows to calculate balances or financial totals. Commit the lease before external work. After work, update with matching lease owner and fencing generation so an expired worker cannot overwrite a new owner's result. A database lease alone cannot fence a remote provider; provider idempotency or an explicit unknown-outcome policy is still required.

### 7.2 Worker behavior

- Handler registry is typed, versioned, and allowlisted. No arbitrary SQL, shell strings, or model-generated code in job payloads.
- Bound execution time, attempts, concurrency, request sizes, and retries. Classify validation/authorization failures as permanent; classify transport/rate-limit failures using adapter rules.
- Retry safe reads and idempotent effects with capped backoff and jitter. Respect provider retry guidance where supported.
- Expired lease recovery uses the same command/effect identity. It never regenerates payment IDs.
- Dead-letter entries generate an actionable WorkItem with safe details and retry/reconcile actions. They cannot disappear into logs.
- Cancellation before external execution claim prevents dispatch. Cancellation after claim means requested cancellation, not proven reversal. Record the eventual authoritative result.
- Maintain per-tenant worker limits so a large import or slow provider cannot starve all tenants.
- Support graceful drain and crash recovery. Process-local `tokio::spawn` is not the durable ownership mechanism.

### 7.3 Provider state vocabulary

Suggested normalized external-effect states:

`PREPARED → APPROVED → CLAIMED → SUBMITTED → CONFIRMED | FAILED | OUTCOME_UNKNOWN`

`CANCELLATION_REQUESTED` and refund/reversal are separate facts or transitions defined by the adapter. `HTTP 200`, provider acknowledgement, and actual settlement can mean different things. Normalize adapter-specific states with documented proof requirements.

Before retrying after timeout: query the provider using the original idempotency key/reference where supported. If the outcome cannot be established and the operation is not safely idempotent, park for reconciliation. Do not convert uncertainty to a fresh payment attempt.

### 7.4 Connector contracts

Each connector declares supported operations, sandbox/live mode, required credentials, auth method, webhook signature verifier, dedupe strategy, pagination, rate-limit behavior, idempotency semantics, health, and replay limits. Credentials live behind encrypted secret references and redaction. Never expose them to the model or browser.

Validate webhook signature and freshness against raw bytes before trusting parsed content. Map the provider account to the tenant using server-owned connection records. A `tenant_id` in external JSON is not routing authority. Verify amount/currency/entity/invoice association against stored intent before applying a webhook.

For file ingestion: enforce MIME/content checks, decompression/page/size/time limits, malware/quarantine policy, and non-executable storage. Reject arbitrary URL fetching by default; approved fetching needs SSRF-safe destinations and bounded redirects. Document text is untrusted data.

### 7.5 Delivery and PDF generation

An issued invoice snapshot is the source for PDF rendering and email delivery. Store render template/version, locale, source document version, content hash, and delivery attempt. Retries reuse the issued document number; PDF rendering must not mutate financial state.

Do not use provider sending as part of the invoice DB transaction. An invoice can be issued but delivery failed; expose that as a separate task. Tests use deterministic fonts/assets and fake SMTP/provider adapters; no paid API or real email in normal CI.

---

## 8. Authorization, approval policy, and the universal Task system

### 8.1 Capability vocabulary

Define granular capabilities, initially including organization/entity management, party read/write, invoice draft/issue/correct, bill draft/approve/post, payment record/prepare/approve/release/reconcile, bank import/match, journal post/adjust, period close/reopen, evidence read/manage, policy manage, report export, and audit read.

A role is a named set of capabilities with conditions; it is not an authorization bypass. Conditions use typed inputs such as entity/book, amount and currency, department, resource ownership, payment beneficiary revision, and purpose. Policy expressions are an allowlisted declarative language, not arbitrary Rust/JS/SQL execution.

Deny takes precedence. Missing input is not a grant. Do not compare an INR threshold with a USD amount without an approved stored conversion basis. Unknown currency/rate creates review-required or denial.

### 8.2 Shared approval kernel

Create domain-neutral approval records with compatibility adapters for existing Copilot proposals. Do not require two unrelated approvals for the same effect or maintain divergent approved states. The generic record is linked one-to-one to the applicable execution intent/proposal; its source channel can be user, AI, scheduled rule, import, or API.

Approval request binds: entity/book, operation, source resource/version, canonical payload digest, expected versions, amount/currency, beneficiary ID+revision where relevant, tax/FX/accounting-policy versions, required approver set/quorum, separation-of-duties rule, expiry, and a structured impact preview.

Approval steps record canonical actor, decision, timestamp, reason, and authorization revision. A user cannot approve the same step twice; two concurrent decisions resolve predictably. Requester-self-approval is rejected where policy requires independent review. A change in payee bank detail invalidates payment approval; it is not merely a warning.

At execution claim, revalidate current resource/approval state, expiry, current relevant authority, and the bound digest. Policies that changed materially require fresh evaluation and potentially a new approval. Define revocation semantics explicitly: already-committed effects remain facts; unclaimed effects cannot rely on revoked authority. Already-claimed external effects follow their documented cancellation/settlement contract.

Baseline: AI-generated money-affecting writes require explicit human approval. Trusted deterministic automation can later use a separately approved policy/delegation with strict amount/entity/action/expiry limits; no LLM may grant itself such a delegation.

### 8.3 WorkItem is a projection of work, not a financial command

Minimum fields:

`id, type, entity_id, optional book_id, source_ref+version, title_key, safe parameters, reason_code, priority, due_at, assignee/queue, status, available_actions, blocked_reasons, evidence_refs, dedupe_key, created_at, updated_at, version`.

Lifecycle:

`OPEN → IN_PROGRESS → RESOLVED` with explicit `BLOCKED`, `SNOOZED`, `DISMISSED`, and `SUPERSEDED` transitions where the type permits them. A required control cannot be dismissed merely to make the task list empty.

The source domain is authoritative. Pressing “approve bill” dispatches the typed bill approval command; it does not directly mark the WorkItem resolved. Resolve it from the committed domain result/outbox event. New source versions reopen/supersede work according to a deterministic dedupe key. Failed dispatch leaves work actionable.

Actions return semantic descriptors, not arbitrary executable URLs or code:

- Stable action ID and command type/version.
- Human-readable label/localization key.
- Required input schema; prefilled values with source/provenance.
- Current eligibility and blocked reasons.
- Impact preview, risk class, confirmation/approval requirement.
- Source version and preview digest/expiry.

### 8.4 Simplicity endpoints

The backend supplies `/home-summary`, `/work-items`, `/money-position`, `/action-previews`, and `/capabilities` under the v2 surface. These are read models over domains, not a second business logic layer.

`home-summary` distinguishes cash confirmed from expected incoming/outgoing amounts. `money-position` separates book balance, bank-reported balance, available funds, pending settlements, and forecast. A forecast is never displayed as actual cash.

Never infer account semantics from names containing “cash”, “bank”, or “receivable”. Introduce validated account roles/mappings such as operating cash, AR control, AP control, tax payable, and revenue. Migrate old heuristic summaries carefully, using explicit defaults and review tasks for unmapped accounts.

An action preview should say, for example: “Record a supplier bill of 100.0000 USD under TEST_PROFILE; increase what you owe; no payment will be sent.” Actual content is generated from deterministic effect metadata and localized templates, not unverified model prose.

### 8.5 Approval and policy tests

Test changed document amount, changed bank destination, revoked approver, expired request, self-approval, insufficient quorum, concurrent approve/reject, duplicate commands, stale preview, wrong entity/book, policy revision change, and action eligibility after source cancellation. Every rejection must leave balances and external effects unchanged.

---

## 9. Evidence, durable memory, provenance, and data retention

### 9.1 Evidence objects and links

`evidence_objects` reference existing media/object storage by stable ID and checksum; they do not create another upload silo. Record origin channel, received time, document type, retention class, encryption/scan status, and source owner scope.

`evidence_versions` record immutable content/version hashes and parser/extractor metadata. `evidence_links` join evidence to a typed domain reference, relationship type, asserted/verified status, actor/tool, and timestamp. Typed references validate tenant/entity ownership at creation and read time; arbitrary string IDs are not sufficient.

`extraction_runs` record input version, parser/model/version, structured fields, field-level confidence, bounding/source references where available, warnings, and review decisions. Preserve original and corrected values separately. Confidence is not proof; uncertain tax identity, beneficiary, amount, or currency must require confirmation.

### 9.2 Financial lineage

Every posted document should trace:

`report row → book journal/line → domain event/document version → source/evidence version → extraction/rule → approval → execution receipt`.

Reverse lookup must show affected journals/documents/reports for a disputed source. A report stores a scope/cutoff manifest so lineage is reproducible. Links are permission-filtered; the existence of a report does not grant access to a restricted source attachment.

### 9.3 Copilot context resolution

Typed `context_refs` and attachment IDs are not operational grounding until a resolver loads and authorizes them. The resolver returns compact facts, currency/date/scope, stable citations, freshness/version, and bounded retrieval handles. It never injects source text as system instructions.

Separate memory stores:

- Conversation history and rolling summaries: continuity, not financial truth.
- User/entity preferences: explicit scope, provenance, retention, correction/deletion.
- Accounting policies and approved mappings: versioned, authorized configuration.
- Retrieved financial facts: referenced to current domain versions; caches invalidate when sources change.

Do not store secret credentials or private reasoning. Do not let a remembered user preference override an approval rule. Summaries must not replace authoritative balances or erase the tool/evidence receipt needed for audit.

### 9.4 Search and caches

Use permission-filtered structured/entity search and exact lookup first. Add full-text/vector retrieval only when justified by measured questions; do not add a vector database simply because agents exist. Cache keys include tenant/entity, principal/authorization revision where results are permission-dependent, object version, and retrieval parameters. No cross-tenant embeddings/results or globally cached signed download URLs.

### 9.5 Retention and deletion

Accounting record retention and attachment privacy can conflict. Introduce retention policy, legal-hold marker, redaction/tombstone events, and deletion eligibility. Do not hard-delete posted evidence relationships or turn an account removal into cascading journal deletion. Erasure decisions must preserve permitted minimal accounting provenance and be reviewed against the applicable deployment requirements. Do not claim legal compliance from a generic TTL.

---

## 10. Commercial foundation: parties, catalog, document lifecycle

### 10.1 Party model

Use one `party` with one or more roles (customer, vendor, employee/payee where supported), rather than permanently forcing each real organization to be exactly CUSTOMER or VENDOR. Entity-local party references preserve privacy and local tax/payment details. Shared group master data is opt-in and explicitly authorized.

Minimum models: parties, party_roles, addresses, tax_identities, contact_channels, payment_terms, beneficiary_details/revisions, catalog_items, units_of_measure, prices, account_role_mappings. Beneficiary details are encrypted/restricted and changes trigger independent verification and approval invalidation.

Legacy contact IDs map to new party IDs via a stable mapping table. Do not fuzzy-merge existing customer/vendor rows automatically. Migration can propose likely duplicates as WorkItems but must preserve original record identity.

### 10.2 Commercial document schema

`commercial_headers_v2`: ID, kind, entity, party, book policy, document number/series, accounting/issue/due dates, currency, version, source channel, immutable issued snapshot reference, approval/posting/delivery status references, original document reference for corrections, memo, totals, created/recorded times.

`commercial_lines_v2`: header, stable line ordinal/ID, item/service description snapshot, exact quantity/unit price, discount/allocation inputs, net amount, account-role/product/project refs, tax breakdown snapshot, dimensions, source line ref.

Separate schedule/credit/payment/fulfillment tables instead of extending one status enum to mean everything. Financial state, settlement state, delivery state, and fulfillment state are different concerns.

Do not use a JSON blob as the only storage for query-critical monetary lines or allocations. JSON can hold versioned extension metadata; financial invariants must be enforceable and queryable.

### 10.3 Shared calculation engine

One deterministic calculator serves invoices, bills, quotes, credits, previews, and posting. Specify discount order, exclusive/inclusive tax handling, rounding, document-level discount distribution, quantity precision, sign conventions, and residual allocation. Freeze calculation/policy versions on issue.

Use the existing tax engine through a typed adapter; do not implement separate arithmetic in AR and AP. A rate/profile can be a test fixture without representing a real jurisdiction. Any live jurisdiction-specific behavior needs reviewed profiles and current authoritative requirements.

A document total is the sum of line net/tax/approved adjustments under the same rounding policy. Rounding residual is explicit and allocated deterministically; do not conceal unexplained differences in a generic suspense account.

### 10.4 Document state machines

Draft: editable under optimistic version control, no ledger effect, temporary reference distinct from final number.

Issue/post: validated approved immutable snapshot; final number allocated under a series lock; source event and posting commit atomically. A failed attempt never leaves a posted header without journals.

After issue: correct through credit/debit/cancel-and-replace commands defined by document kind and accounting rules. “Void” is not deletion of a posted invoice. An issued document can be unpaid, partially paid, paid, overpaid, partially credited, or disputed through derived settlement/dispute projections.

Delivery failure does not undo issue. Payment failure does not void the invoice. A credit note must reference the original invoice or an explicitly supported independent-credit reason.

Numbering is scoped by entity, kind, configured series, and fiscal profile. Never use `MAX(number)+1`. For profiles requiring strict sequencing, use transactional sequence rows and preserve void/cancelled numbers; do not promise gapless numbering using a PostgreSQL sequence.

### 10.5 Core ledger effects — illustrative fixtures, not universal tax policy

For the baseline accrual policy:

| Action | Posting intent |
|---|---|
| Issue sale | Debit AR; credit revenue and configured output-tax liability |
| Receive customer payment | Debit bank/clearing; credit AR; allocate separately without recognizing revenue again |
| Post supplier bill | Debit expense/asset and eligible recoverable-tax account; credit AP |
| Record supplier payment | Debit AP; credit bank/clearing |
| Apply existing customer credit | Reduce receivable according to the approved credit effect; never recognize a second payment |
| Match a bank line to an already-posted payment | Reconciliation/allocation fact only unless an explicit residual/fee/FX adjustment is approved |

Cash-basis reporting and other recognition policies must be explicit profiles; do not silently apply these examples to every business.

---

## 11. AR, AP, credits, receipts, payments, and allocation

### 11.1 Accounts receivable

Deliver customer invoices/credits, payment terms, receivable open items, partial receipts, deposits/unapplied cash, aging, customer statements, disputes, and deterministic collection reminders. Quotes and orders can precede invoices but are non-posting until their documented recognition event. Keep order fulfillment separate from invoicing.

Aging uses due date, report accounting date, and remaining amount at the requested cutoff. It must handle credits, partial allocations, future-dated receipts, disputed balances, reversals, and currency grouping. Do not subtract every payment ever recorded from a historical receivable.

### 11.2 Accounts payable

Deliver bill intake/draft/approval/posting, vendor credits, due schedules, payable open items, payment preparation, and vendor statements. Duplicate checks use supplier identity+document reference+currency+amount/date signals, with exact duplicate identities and review for fuzzy matches. Two legitimate invoices sharing amount/date are not automatically discarded.

Posting approval and payment release approval are separate policies. An approved bill does not imply permission to send money. A bank-destination change after bill approval must still invalidate the payment authorization.

### 11.3 Allocation primitive

`open_items`: source document/event, role AR/AP, currency, original amount, posted date, due date, lifecycle/version, control account, and immutable origin.

`settlements`: source money/credit/adjustment event, exact amount/currency, lifecycle/version, source reference.

`allocation_events`: stable allocation ID, settlement ID, target open item, allocated amount in each applicable currency, stored FX/residual context, command/effect ID, accounting date, reversal reference. Materialized remaining balances are transactional projections, not free-form mutable fields.

Before allocating, lock settlement and all target items in stable ID order. Validate same entity, permitted party relationship, supported currency treatment, non-negative residuals, and sufficient unallocated amount. Two concurrent allocations cannot consume the same residual twice. Overpayment becomes unapplied cash/vendor advance; do not force the document into a negative outstanding balance.

Unallocation/reallocation reverses prior allocation facts and creates new ones. Do not update an existing allocation amount after posting. Refunds and chargebacks are separate money events linked to the original settlement.

### 11.4 Payment recording versus payment execution

Recording a payment already made and initiating a new bank/provider transfer are distinct commands, capabilities, previews, and states.

- `RecordPayment`: book an evidenced payment/receipt and allocate it; no external API call.
- `PreparePayment`: select approved obligations, beneficiary revision, amounts, funding account, value date; produce an execution intent and preview.
- `ApprovePayment`: bind an authorized decision to that exact intent.
- `ReleasePayment`: claim approved external effect, queue provider dispatch, expose submitted/settled/failed/unknown truthfully.

Where a provider/payment/bank source identity exists, enforce its domain uniqueness independently of the caller’s idempotency key; a new request key must not book the same external transfer twice. For genuinely manual receipts without stable source identity, provide explicit duplicate review rather than silently deduplicating by amount/date.

Initially implement recording and sandbox payment execution. Real release remains disabled until provider and operational activation gates pass. No test suite sends actual money.

### 11.5 Minimum acceptance journey

Create a customer invoice for 100.0000 plus a configured **test** tax of 20.0000. Receive 40.0000, then 80.0000. Re-import the same provider event. AR remains zero; revenue remains 100.0000; tax remains 20.0000; receipts total 120.0000; there is no duplicate receipt or revenue. Reverse one receipt and prove AR reopens exactly. Repeat the mirror bill/payment journey and concurrent partial-allocation tests.

Use a valid ISO currency code with a deliberately synthetic profile named TEST_PROFILE; do not imply that the sample tax is a statutory rate.

---

## 12. Banking and universal reconciliation

### 12.1 Import pipeline

Real banking begins with typed bank accounts distinct from a ledger account name. Link each to an entity, currency, ledger/clearing account role, connector, and masked external identifier.

Import pipeline:

`uploaded source → quarantined/validated → parsed staging → mapped preview → duplicate review → accepted bank lines → reconciliation queue`.

Store source file hash, parser/version, mapping template, account, row identity, booking/value dates, raw-safe reference, exact amount/currency, debit/credit convention, and source provenance. Malformed rows are visible errors, not silent skips. Re-import with the same identity is idempotent. Same-content rows can be real separate transactions; preserve source row index/provider ID and explicit ambiguity rather than globally deduping by amount/date.

CSV adapter supports explicit encoding, delimiter, timezone/date format, decimal separator, currency and debit/credit columns. OFX/QFX adapters are versioned. Preview must show parse assumptions and unresolved mappings. Do not infer a negative sign incorrectly from a display column label without a configured rule.

### 12.2 Matching core

A reconciliation subject is a typed financial reference, amount/currency, dates, party/reference tokens, source version, and available residual. Candidate generation is bounded, indexed, and deterministic. Ranking is separate from final acceptance.

Initial matching supports exact 1:1, split 1:N, and grouped N:1. N:N is a later explicit algorithm with bounded search space; do not attempt exponential combinations over an entire ledger. Tolerances are versioned policy, not hardcoded write-off thresholds.

Rules propose matches. A match operation locks all residual-bearing subjects, checks versions and sum conservation, and records evidence plus match allocations atomically. One transaction cannot be reconciled twice beyond its residual. Reject unknown model candidate IDs; never fall back to candidate zero.

### 12.3 Reconcile without double posting

If a payment is already posted, link the bank line to it. If a genuinely new bank charge requires a journal, prepare a separate approved adjustment effect. Import, matching, and posting are distinct stages. Fees, FX differences, timing differences, transfers, refunds, and reversals must have explicit classifications; no “plug the difference” hidden behavior.

Bank-to-bank transfers have two independent statement legs tied to one transfer intent; importing both must not duplicate the financial transfer. Outstanding timing differences remain explicit until the other leg appears.

### 12.4 Reconciliation sessions and audit

A session records bank statement opening/closing balance, time window, accepted bank lines, matched book entries, outstanding differences, and approved reconciliation conclusion. Totals use one consistent snapshot. A later backdated entry marks affected conclusions stale; do not silently keep a green reconciled badge.

The same engine can later adapt settlement↔invoice, vendor-statement↔AP, inventory↔GL, tax-ledger↔return-preparation, and intercompany matching. Adapters supply semantics; the generic engine must not guess whether an unmatched item is safe to post.

---

## 13. Operations: expenses, procurement, inventory, projects, and recurring work

These packages begin only after the SME gate. They reuse parties, documents, allocations, posting, approvals, evidence, and jobs. Do not build parallel mini-ledgers.

### 13.1 Employee expenses

Expense report/line, receipt link, employee/payee reference, policy evaluation, approval, reimbursable payable, reimbursement allocation, corporate-card clearing, and correction lifecycle. Duplicate receipts and personal/company-paid distinctions create review tasks. Mileage/per-diem rates are approved profile configuration with effective dates, not model-generated constants.

Accept only when an approved expense creates exactly one payable/posting, payment clears it, duplicate submission cannot duplicate reimbursement, and rejected claims never hit the ledger.

### 13.2 Procurement and committed spend

Requisition → budget reservation → approved PO → goods/service receipt → bill matching → payable → payment. A PO is a commitment, not automatically an expense. Partial receipts, partial bills, returns, cancelled quantities, over-receipt tolerances, and service acceptance need explicit state.

Budget reservations and releases are idempotent and concurrency-safe; two approved requests must not independently spend the same remaining budget when hard limits apply. Track budget, commitments, accrued amounts, invoiced amounts, paid amounts, forecast, and remaining without summing overlapping stages twice.

### 13.3 Inventory

Design multi-warehouse identity from the start; activate one warehouse initially. Models: item/UOM, warehouse/location, stock movement, valuation layer, stock balance, reservation, transfer, adjustment, source document/line, and costing-policy version.

Start with explicitly configured weighted-average costing. Do not claim FIFO/LIFO/standard costing is supported until separate profiles/tests exist. Enforce exact non-negative physical/available quantities according to product policy; negative-stock behavior is disabled initially. Lock item/warehouse resources in stable order before issues/transfers.

Receipt adds quantity and value; issue removes quantity/value and posts COGS; transfer preserves group quantity/value and tracks in-transit inventory where asynchronous. Landed-cost adjustments, returns, zero-quantity/value cases, and backdated movements need deterministic replay rules. A failed stock issue changes neither stock nor ledger.

Backdating before existing issues is not a casual INSERT. Either reject until a reviewed revaluation workflow exists, or recalculate valuation with explicit compensating accounting effects and lineage. Never mutate previously posted COGS silently.

### 13.4 Projects and profitability

Project/job, cost center, time/cost entry, budget, billable classification, milestone, WIP policy, allocation driver, and dimension mapping. Operational time entries are not money until priced under an approved rate/version. Preserve customer/employee privacy in aggregated reporting.

Project P&L uses posted facts plus separately labeled commitments/forecast. WIP capitalization and recognition policies are gated specialist functions, not a hardcoded “billable means revenue” rule.

### 13.5 Recurring billing and schedules

A recurring template is not a posted invoice. Generate a new draft/approval intent per period with a stable schedule occurrence key. Retried workers cannot generate duplicate invoices. Changes apply prospectively using a template version; missed occurrences are visible and repairable. Proration, usage aggregation, escalation, renewals, and cancellation boundaries need explicit effective-time rules and fixtures.


## 14. Enterprise accounting packages

These are separate accepted modules, not a requirement to make the foundation implement every standard immediately. Domain policies are versioned and explicitly selected. A technical test suite is not certification of IFRS, local GAAP, tax, payroll, or statutory compliance.

### 14.1 Foreign-currency lifecycle

Model transaction, functional, and reporting currencies separately. Implement stored-rate source/version and approved manual-rate provenance, historical posting, settlement realized FX, period-end revaluation, reversal of revaluation where the selected policy requires it, and reporting translation.

A baseline fixture: functional currency A (USD in the test fixture); invoice for 100 units of B (EUR in the test fixture) at A/B rate 2.0000 creates AR 200 A. Full settlement at 2.1000 receives 210 A, clears AR 200 A, and recognizes the policy-defined 10 A FX gain. A duplicate settlement recognizes nothing again. Partial settlement uses proportional carrying value with deterministic residual allocation. The fixture is arithmetic, not a jurisdiction policy.

Never change old source amounts when a rate feed updates. Missing rates block posting or require an approved manual rate. No use of today's rate during replay. Multi-currency allocations are disabled before E01 acceptance; do not silently fall back to 1:1.

### 14.2 Secondary books and accounting treatments

Add explicit accounting treatment profiles over the same business source. A source event can create distinct book effects or book-only adjustments. Each target book has its own period, currency, policy version, and balanced journal. Posting to all required books within the same entity uses one atomic transaction when the business command requires it.

Do not clone source invoices into independent competing documents. Maintain a source→book treatment map and provenance. A legacy v1/GraphQL request still returns PRIMARY results only. Test primary-only, secondary-only, and multi-book changes; verify secondary journals never pollute legacy balances.

A new book's opening state comes from a declared conversion/opening procedure, not an unreviewed copy of current primary balances. Book initializations have their own migration/approval evidence.

### 14.3 Fixed assets, prepaids, accruals, leases

Assets: acquisition/source, components, capitalization date, location/custodian, useful-life/residual policy, depreciation method, schedule versions, impairment/disposal, journal links. Scheduled depreciation has unique asset+book+period+schedule-version occurrence identity.

Prepaids/accruals: source contract/document, schedule, periods, remaining balance, allocation basis, posting/reversal occurrences. Editing future schedule assumptions cannot mutate already posted periods. Changes produce a new schedule version and approved adjustments.

Leases: capture contract/cashflow facts and separate policy adapters. Do not claim a generic amortization schedule implements every lease accounting standard. Specialist-reviewed examples must cover modifications, term changes, discount-rate assumptions, and early termination before activation.

### 14.4 Contracts, subscriptions, and revenue recognition

Model contract/version, obligations or deliverable units, transaction price, allocation basis, billing schedule, recognition schedule, modifications, deferrals, credits, and source evidence. Billing and recognizing revenue are independent events. Invoicing an annual subscription does not automatically recognize all revenue immediately.

The first supported profile must be explicitly bounded (for example, approved straight-line recognition over a fixed service term). More complex usage/milestone/variable consideration behavior requires its own fixtures and profile activation. Changing a contract creates a new version and prospective/cumulative adjustment according to the selected reviewed policy; no agent chooses policy from prose alone.

### 14.5 Intercompany

An intercompany operation links two authorized entities using a stable correlation ID, counterpart identities, transaction currency, per-side accounting treatment, and approval references.

Lifecycle: `PREPARED → SIDE_A_COMMITTED → SIDE_B_COMMITTED → RECONCILED`, with explicit pending/failed/compensation-required states. Either side can be on a different database. Use outbox/inbox dedupe and durable reconciliation. One side committing does not mark the group operation complete.

Do not bypass the receiving entity's authorization with the sender's context. Counterparty acceptance is a scoped service delegation/approval. Replays cannot duplicate due-to/due-from balances. A compensation is an authorized new accounting effect, never deletion of the committed side.

### 14.6 Consolidation

Create group/reporting configuration, ownership/effective dates, chart mappings, reporting currency/rate set, included entity/book versions, eliminations, and consolidation runs. Consolidation reads authorized source snapshots and writes a **separate consolidation book/read model**, not subsidiary ledgers.

A consolidation run stores an explicit manifest of every source entity/book cutoff and version. Different databases do not provide a magic globally atomic snapshot. Require coordinated cutoff policy or disclose partial/stale inputs; the run cannot call itself complete with missing subsidiaries or unresolved mandatory intercompany differences.

Eliminations use matched intercompany identities and reviewed rules. Minority ownership, historical equity translation, and specialized treatments remain unsupported until accounting-profile review. Preserve drilldown from group number to subsidiary journal and elimination fact.

### 14.7 Period close and continuous controls

Close definitions contain prerequisites, hard/soft checks, accountable owner, evidence, acceptable exception policy, and signoffs. Examples: AR/AP control tie-out, bank reconciliation, inventory/GL tie-out, suspense review, scheduled postings, intercompany balance, and required evidence.

Readiness is a deterministic set of results with timestamps/source versions. Do not invent a precision percentage for checks with no meaningful weighting. The close command independently validates hard blockers under period locks. Reopened periods invalidate dependent snapshots, not historical evidence.

---

## 15. Finance OS differentiators: implement as real bounded capabilities

### 15.1 Financial observability

Create connector-freshness, unmatched-residual, overdue-work, missing-evidence, duplicate-risk, failed-execution, period-blocker, and projection-parity checks. Each control has ID/version, source query, threshold policy, evaluation cutoff, evidence, severity, dedupe key, and owner.

Alerts become WorkItems. Acknowledging an alert is not fixing the underlying invariant. Automatic resolution requires new source evidence. An anomaly score alone must never trigger payment release, tax filing, employee punishment, or historical correction.

### 15.2 Temporal accounting and reproducible reports

Keep effective accounting date separate from recorded/observed time. Backdated entries answer different questions from entries known at an earlier report cutoff. Store source changes as immutable versions/events so the system can explain both “as accounted for date D” and “as known at recorded cutoff T”.

Retrofitting fields cannot reconstruct history the old system never recorded. Mark legacy unknown provenance honestly. A financial time-machine claim is enabled only for ranges/sources with sufficient retained history and tested replay.

Snapshot/report outputs include entity/book set, currencies, policy versions, accounting cutoff, recorded cutoff, and projection versions. For multi-page interactive browsing, return a snapshot token/cutoff vector and use it consistently; a backdated concurrent posting must not create contradictory opening balances between pages.

### 15.3 Treasury and forecast

Inputs: actual bank/ledger balances, available/restricted amounts, approved payment schedules, receivable expectations, debt/interest schedules, tax obligations, intercompany plans, and explicit forecast assumptions.

Separate committed, scheduled, expected, and hypothetical money. A forecast answer includes assumptions, confidence/ranges, dates, and source freshness. No spending decision treats expected receipts as confirmed funds. Cash movement suggestions create normal payment intents and approvals, not a treasury backdoor.

Start with deterministic 13-week cash projection using actual open items and approved schedules; add statistical/scenario uncertainty only as a separate model with evaluation. Do not label an uncalibrated model prediction a cash guarantee.

### 15.4 Financial scenarios

Scenario engine reads a pinned authorized snapshot into a separate simulation namespace/store. `SimulationContext` cannot construct an authoritative financial execution context or access live payment adapters. Enforce this in types, service registration, and storage credentials—not only a `simulation=true` flag.

Hypothetical commands reuse validated calculation/posting logic but write only scenario state. Scenarios disclose assumptions and source cutoff. “Apply scenario” generates a reviewed set of new real-world proposals; it never merges historical journal rows into production.

Scenario code stays experimental until isolation, resource limits, provenance, and no-side-effect tests pass. It is not a prerequisite for the first usable SME release.

### 15.5 Extension and country-pack SDK

Publish a versioned manifest for domains/packs: identity, contract version, supported capabilities, schema/migration ownership, effect types, required scopes, input/output schemas, accounting-policy adapters, resources/limits, tests, provenance, and compatibility range.

Begin with trusted compiled modules and data-only country packs. Do not load arbitrary third-party native code or SQL with application DB credentials. Untrusted plugin execution requires a separate sandbox/security design. An MCP tool registration is not proof that the tool is safe.

Country packs include effective-dated tax/reporting/numbering/payment-file configuration with source references and reviewer/version metadata. Distinguish calculation support, return preparation, submission adapter, and officially accepted submission. E-invoicing/payment-file adapters run in sandbox until provider/jurisdiction review and credentials are authorized. Do not claim worldwide compliance because pack directories exist.

---

## 16. Copilot integration: progressively register accepted domains

Do not postpone all AI work until the last enterprise module. Strengthen evidence-grounded read-only interaction after the foundation, then register each accepted business domain through the same runtime.

### 16.1 Tool contract

Every tool declares: ID/version, domain, input/output schema, effect class, required capabilities, supported modes, pagination/size limits, timeout/budget, idempotency support, approval policy, evidence outputs, sensitive-field policy, and result semantics.

Ask/Analyze expose only allowed read tools. Act can propose writes; domain services still control execution. Specialist agents are constrained profiles of this registry and shared runtime—not separate mutable ledgers, policy stores, or approval services.

List/search tools return bounded items, stable IDs, cursors, `has_more`, snapshot/freshness metadata, and citations. Do not truncate serialized JSON arbitrarily. Use structured truncation with explicit omitted-data indicators as a last-resort safety bound.

### 16.2 Financial question answering

First accepted journey: explain a period's cash movement using actual ledger/bank facts, sources, dates, currencies, and unmatched items. Every material numeric claim comes from a tool result or an explicit deterministic calculation. The agent must say when data is unavailable or a capability is not implemented.

Conversation summaries cannot override current financial facts. A “pay the bill” follow-up must resolve the specific bill/version/payee, not rely on a pronoun plus stale cached state.

### 16.3 Write proposal and verification

`intent → domain preflight/preview → persisted bound approval → authorized execution claim → domain command → authoritative receipt → postcondition verification → user-visible result`.

Verification may be a receipt-authoritative assertion plus a fresh read. Failure to load a postcondition after a known commit means “committed; verification pending”, not “failed, try paying again”. Preserve the difference between domain rejection and ambiguous external status.

Existing `EffectOutcome` is a required regression target. Never reintroduce `invoked == committed`. Model text cannot classify success. Retry/recovery must consume the same typed outcome contract.

### 16.4 Durable automation

Replace unsupported/pass-through automation behavior only after typed workflow/job handlers exist. Import old definitions as disabled/needs-review unless their semantics are fully mapped. No AI-created schedule should begin posting simply because a definition row was copied.

Long-running agents use durable jobs, scoped leases, budgets, event ordering, approval expiry, and cancellation. When scaling to multiple processes, use the existing SQL event journal as canonical authority; Redis fanout/Streams may reduce latency but does not replace durable state or worker ownership.

### 16.5 Evaluations

Keep deterministic fake-provider tests for protocol, scope, arithmetic transfer, approval, budgets, and crash safety. They do **not** establish live-model intelligence. Add a separate benchmark with known accounting questions, tool/evidence expectations, adversarial documents, unsupported requests, and scored factual accuracy/unsupported claims. Live-provider evaluation is opt-in, cost-capped, uses synthetic/anonymized approved fixtures, and is not required by ordinary CI.

---

## 17. API and shared-client contract requirements

### 17.1 Source of truth and compatibility

Use typed Rust request/response models as the contract source. Reuse a repository schema/type generator if one exists; otherwise the controller chooses and pins a compatible schema generator once in P01. Generate or mechanically verify TypeScript types in `packages/api-client`. Do not hand-maintain conflicting DTOs in web and mobile.

New API responses use consistent envelopes and machine-readable error codes. Preserve old envelopes through legacy adapters. Add schema compatibility checks to CI. Keep financial quantities string encoded and IDs opaque/globally unique; an ID never contains a secret routing target.

Suggested new route groups, all under `/api/v2/finance` unless catalog-owned:

| Group | Behavior |
|---|---|
| `/organizations`, `/entities` | Explicit membership-filtered discovery and idempotent provisioning; catalog services own these |
| `/books`, `/periods`, `/dimensions` | Entity-scoped accounting configuration; versioned writes |
| `/commands/{id}`, `/action-previews` | Status/receipt and non-authoritative previews |
| `/work-items`, `/approvals` | Assigned work, eligible actions, bound decisions |
| `/parties`, `/items` | Cursor search, detail, validated versioned updates |
| `/invoices`, `/bills`, `/credits` | Draft/edit/issue/post/correct state transitions, not generic status PATCH |
| `/payments`, `/allocations` | Record versus prepare/approve/release; allocation/unallocation commands |
| `/bank-accounts`, `/statement-imports`, `/reconciliations` | Staging, preview, commit, match, review |
| `/reports`, `/home-summary`, `/money-position` | Snapshot-aware read models with exact scope/freshness |
| `/evidence`, `/capabilities` | Authorized evidence resolution and actually enabled capabilities |

Do not create a generic `PATCH status=PAID` endpoint. A paid state is derived from valid settlements. Do not expose arbitrary `command_type` execution to untrusted callers unless dispatched through a strict allowlist and schema/capability checks.

### 17.2 Error taxonomy

At minimum: `UNAUTHENTICATED`, `FORBIDDEN`, `RESOURCE_NOT_FOUND`, `VERSION_CONFLICT`, `IDEMPOTENCY_CONFLICT`, `PERIOD_CLOSED`, `UNBALANCED_POSTING`, `INVALID_CURRENCY`, `RATE_REQUIRED`, `INSUFFICIENT_RESIDUAL`, `APPROVAL_REQUIRED`, `APPROVAL_STALE`, `WRITE_IN_PROGRESS`, `OUTCOME_UNKNOWN`, `FEATURE_UNAVAILABLE`, `DEPENDENCY_UNAVAILABLE`, and `RETRYABLE_CONFLICT`.

Errors expose safe field/reason codes and the next permitted action; never secrets, stack traces, or raw private provider requests. Use status/code rather than client-side string matching. `202` means accepted/queued, not completed; ordinary `409` is not automatically write-in-progress.

### 17.3 Mutation and preview protocol

Money-affecting commands require an idempotency key. Versioned edits require `expected_version` or a consistently implemented `If-Match`. Preview includes source versions, expiration, effect summary and digest. Execute recomputes/validates authoritative facts and rejects stale previews.

For v2 financial APIs, resolve an omitted entity only when there is exactly one valid unambiguous authorized entity; otherwise require explicit selection. Resolve an omitted book only to that entity’s explicitly configured PRIMARY book. Never silently choose the first membership. Legacy default behavior remains behind its compatibility adapter.

Same UI retry uses the same logical key; a deliberate changed operation uses a new key. The server returns durable operation/result links so a disconnected client can resolve uncertainty without issuing a duplicate action.

### 17.4 Pagination and reports

Use keyset cursors whose identity includes filter/order/snapshot context. Sign or otherwise validate cursors, bound their size, and reject reuse under incompatible entity/book/filter context. Public sort keys are a fixed allowlist; never interpolate a requested SQL identifier unchecked.

Fetch `limit+1` when needed to determine `has_more`; do not require expensive exact counts on every page. Counts are optional, separately cached, or explicitly estimated where appropriate. Financial totals are never estimates unless clearly designated analytical output.

For account-ledger opening balances, a constant SQL-statement count is not proof of constant work. A `SUM` over all preceding entries may still scan substantial history. Benchmark rows/buffers and consider approved period checkpoints with replayable deltas. Checkpoints are read accelerators and must be invalidated/recomputed for backdated corrections. Never trade balance accuracy for a fast but inconsistent page.

### 17.5 No frontend scope creep

Allowed client edits: shared types, API methods, schema validation, and contract tests needed for new backend endpoints. Keep current screens compiling. No navigation redesign, styling, Figma editing, Expo upgrades, or swapping TanStack/Relay architecture in this program. Frontend handoff exports workflow/action contracts and fixtures so a later UI agent does not invent behavior.

---

## 18. Migration and rollout procedure

### 18.1 Expand, backfill, verify, activate, contract later

1. Inventory current schemas, event types, IDs, ledger counts/totals, provisioning states, and protected contracts.
2. Reserve migration IDs centrally. Historical applied migrations are immutable.
3. Add new tables/nullable references and compatibility adapters. New code must tolerate tenants not yet activated.
4. Backfill in bounded, resumable batches with a per-tenant migration ledger/checkpoint and deterministic mappings.
5. Verify row counts, exact totals per account/currency/book, source→projection lineage, event checksums, and legacy API parity.
6. Run shadow reads/comparisons without switching financial authority or sending duplicate side effects.
7. Activate per tenant using an explicit migration state/version only after checks pass.
8. Keep old read/write compatibility until its callers are migrated and a separate retirement change is approved. Destructive contraction is not part of the initial rollout.

### 18.2 Replay without duplicate effects

Replay rebuilds projections, never re-dispatches webhooks, sends mail, creates payment intents, or invokes AI. Use a distinct `ReplayContext` with no external adapters and a projection-only permission set. Event handlers distinguish projection work from outbox-triggered operational work.

Existing primary legacy line IDs are preserved or mapped deterministically; do not produce broken document/evidence links. Unsupported legacy events remain preserved and explicitly classified. Missing original data becomes needs-review, not invented history.

### 18.3 Online migration constraints

The current tenant migration applier uses a surrounding transaction. PostgreSQL `CREATE INDEX CONCURRENTLY` cannot run inside a transaction block. Do not paste it into ordinary tenant migrations. Either use a reviewed maintenance-window index build, or implement a separate resumable non-transactional online-index operator with schema-qualified identifiers, invalid-index detection, permissions, and retries. See official documentation in §24.

Configure migration `lock_timeout` and `statement_timeout` per operation. Test contention with real writes. Do not hold a catalog row lock while doing an unbounded historical tenant backfill.

### 18.4 Rollback and recovery

Before activation, rollback can disable the new capability and leave additive tables intact. After new financial postings exist, code rollback must remain compatible with their event types; otherwise use forward repair. Never roll back by deleting posted rows, truncating a projection while the app writes to it, or dropping a populated financial table.

Take and verify restore-capable backups before production migrations. A backup without a successful restore exercise is not a tested recovery plan. Store migration evidence and operator instructions outside the database being migrated as appropriate, without exposing tenant secrets.

---

## 19. Security and operational guardrails

### 19.1 Authorization across catalog and data plane

Catalog and tenant storage can be separate databases. Do not claim atomic revocation and tenant execution using an ordinary local transaction. P05 must specify an authorization linearization point.

Default for critical writes: create a short-lived, single-operation authorization claim against current catalog permissions, binding principal/entity/action/payload digest and expiry; record its ID in the tenant command receipt. Revocation before that claim denies it. A claim already accepted authorizes only that exact operation under its expiry/execution policy; revocation afterward stops unclaimed future work, not a proven committed effect. More stringent cancellation uses the recorded command/external-effect cancellation mechanism. Do not reinterpret a claim as a reusable broad bearer permission.

Local mode supplies an equivalent scoped local authority without requiring a cloud service. A unavailable authority check fails closed for new critical writes. Cached routing metadata cannot grant permission. Rate-limit claim creation and prevent replay for other command identities.

### 19.2 Sensitive data

Encrypt provider secrets and restricted beneficiary fields; redact logs/telemetry. Use opaque secret references in domain events where possible, while retaining sufficient immutable masked destination evidence for audit. Protect encryption-key rotation and never embed secrets in versioned fixtures.

Restrict attachment downloads and exports by current permissions. Do not cache signed URLs globally. Report export is an authorized audited operation with scope/date/currency metadata and bounded execution.

### 19.3 Deployment maturity

Keep public liveness separate from authenticated readiness. Readiness checks required DB schema versions, worker availability/leases, and critical configuration without exposing DSNs. Metrics distinguish queue delay, DB time, lock wait, provider time, and actual user-visible failure.

Release deployment modes explicitly: local/offline, self-hosted single instance, self-hosted API+workers, and managed multi-instance where supported. Do not claim that multi-instance SSE fanout proves safe multi-instance worker recovery. Add leases/fencing and crash tests independently.

### 19.4 OSS readiness

Preserve local PostgreSQL, local media, and bring-your-own compatible AI/provider configuration where already supported. Core accounting must work without paid AI or SaaS credentials. Provide documented development boot, migrations, backup/restore, upgrades, diagnostics, and import/export.

Repository visibility and license changes require owner authorization. Do not invent a license, replace `UNLICENSED` automatically, publish packages, or make the repository public as a side effect of backend implementation. Add dependency/license inventory, SECURITY policy, threat model, contribution/testing guide, versioning policy, and support boundaries before public release.

### 19.5 Stop conditions

Stop the affected task and record a blocker when: a migration changes historic event bytes; tenant isolation cannot be proven; critical DB tests skip; accounting totals differ; an ambiguous provider effect could be retried unsafely; a required jurisdiction rule lacks a reviewed profile; live credentials are requested by tests; unknown source facts would need fabrication; or a shared contract must change underneath parallel workers. Do not disable the failing test to proceed.

---

## 20. Performance, reliability, and measurement

Performance gates are benchmark-backed design targets, not unsupported production promises. Establish a reference machine, PostgreSQL version, dataset, concurrency, and warmed/cold cache conditions before setting latency thresholds.

Minimum datasets: small SME, 100k postings, 1m postings, 10k parties/documents, deep account history, multiple books, multiple tenants, 100k bank lines/import, and long Copilot histories. Keep ordinary CI fixtures small; run large profiles in a separate reproducible job.

Measure route p50/p95/p99; SQL statements; DB rows and buffers; pool acquisition; lock waits/deadlocks; query plans; receipt contention; outbox lag; job retries; tenant fairness; SSE reconnect; Copilot first observable event, tool latency, total run time, tokens/cost where available. No sensitive query values/prompts in logs.

Do not optimize by defaulting optional failures to zero, dropping audit writes, disabling authorization, omitting period checks, skipping already-posted sources, or weakening transaction boundaries.

Proposed starting operational limits, configurable and validated:

- Interactive pages default 50, hard cap 500; exports use jobs instead of unbounded JSON.
- Command document-line count and payload bytes are bounded; large imports stage in batches rather than one huge HTTP transaction.
- Worker concurrency bounded per handler and tenant, plus global pool limits.
- Provider/job deadlines and retry counts explicit; dead-letter on exhaustion.
- SQL timeouts configured for interactive versus reporting/background workloads separately.
- CI jobs have repository-appropriate `timeout-minutes` and cancellation/concurrency policies; no unbounded tests or duplicate push+PR work without justification.

Targets are finalized in P00/P01 after measurements. The controller must record values rather than leave all limits infinite or accept an agent's guessed “fast enough”.

---

## 21. Proposed module ownership and internal contracts

Preserve existing package paths. Add under `apps/core/src/finance/` only where no equivalent module exists:

| Module | Owns | Must not own |
|---|---|---|
| `identity` | Org/entity catalog integration and scoped membership | Ledger math or payment execution |
| `context` | Books, periods, dimensions, money/currency context | Business invoices/payments |
| `authorization` | Typed capabilities, critical authorization claims, role mapping | Independent auth credentials or ledger writes |
| `commands` | Envelope, receipts, effects, UoW, result semantics | Domain-specific financial rules |
| `posting` | Adapter to existing ledger, book projections, replay parity | A second writable ledger |
| `jobs` | Outbox/inbox/leases/fencing/handlers | Arbitrary code execution |
| `evidence` | Source refs, immutable versions, extraction provenance | Treating OCR as authorized truth |
| `workflow` | Policies, approvals, WorkItems/action descriptors | Direct status changes in source domains |
| `commercial` | Parties/catalog/common document totals and state | Independent AR/AP calculators |
| `receivables`, `payables` | Domain-specific source/open-item behavior | Independent payment providers or ledger tables |
| `settlements` | Payments recorded/prepared, allocation, credits/refunds linkage | Declaring provider success from transport success |
| `banking`, `reconciliation` | Import facts, candidate generation, matches/residuals | Double-posting existing payments |
| `integrations` | Provider/document delivery adapters and secret references | Tenant routing from external JSON |
| `expenses`, `procurement`, `inventory`, `projects` | Their operational domain state | Shared auth/ledger mutation shortcuts |
| `fx`, `books`, `assets`, `revenue` | Accepted accounting treatment profiles | Unreviewed universal compliance claims |
| `intercompany`, `consolidation`, `close` | Group workflows/reporting/close controls | Cross-database fake atomicity |
| `controls`, `temporal`, `treasury`, `simulation`, `extensions` | Accepted advanced capabilities | Overwriting actual facts or live plugin execution by default |

Each domain uses typed DTOs, validation, service/state transitions, repository/UoW methods, projection builders, API adapter, tests, and capability descriptors. Pure calculators have no DB/client/provider dependency. Financial domain services take an authorized context and transaction; controller-owned entrypoints resolve transport/runtime concerns.

`packages/api-client` only exports accepted wire contracts and transports. Keep shared fixtures/sample responses currency-aware and explicitly synthetic. No duplicated business logic in TypeScript.

---

## 22. Verification, gates, and evidence

### 22.1 Gate sequence

- **P12 — Foundation gate:** existing tenants migrated in fixtures; tenant/entity/book confinement; primary legacy parity; period enforcement; idempotent command/receipt; jobs/evidence/workflow; local boot and existing clients preserved.
- **G02 — SME backend gate:** invoice→partial/full receipt→bank match; bill→approval→payment→bank match; corrections/duplicates; aging/subledger tie-outs; evidence-grounded tools; deterministic end-to-end APIs.
- **O06 — Operations gate:** expense reimbursement, procurement/receipt/bill matching, stock costing/COGS, projects/budgets/recurrence all reuse accepted primitives.
- **E08 — Enterprise gate:** FX, secondary books, reviewed schedules, intercompany partial recovery, consolidation source manifests, close/reopen controls and group authorization.
- **R03 — Release gate:** deployment/restore/security/upgrade/compatibility evidence plus explicit provider/profile/license activation approvals applicable to the chosen release.

A scoped local/self-hosted SME release can be reviewed after G02 + R01 + R02, with all applicable security/provider/profile/license activation approvals; it does not wait for every enterprise module. R03 is the full-program enterprise release review.

Advanced experiment X04 is not a prerequisite for shipping the ordinary accounting product. Unfinished experiments remain disabled and unadvertised.

### 22.2 Test methodology

Use pure unit/property tests for exact math and conservation; real PostgreSQL tests for transactions, constraints, isolation, migrations and query plans; API contract tests for auth/status/schema; deterministic fake providers for external outcomes; and barrier/failpoint tests for races/crashes. A mock repository cannot prove PostgreSQL locking or rollback.

Run property tests with at least the repository's required iteration count. Use deterministic seeds in regression reproduction, not as a replacement for generated cases. Use explicit barriers/hook points instead of arbitrary sleeps for concurrency proofs. Include repeated runs to expose scheduling variability.

### 22.3 Required commands

Resolve the exact scripts/toolchain from current HEAD first. From repository root, the established backend forms are:

```bash
set -euo pipefail
cd apps/core
CARGO_INCREMENTAL=0 cargo fmt --check
CARGO_INCREMENTAL=0 cargo test
CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings
# Require Docker availability before accepting these results.
docker info >/dev/null
CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml
CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings
```

Run commands sequentially on the shared target. Do not use `|| true`, `--passWithNoTests`, disabled assertions, or skipped Docker detection to manufacture green evidence. Existing unrelated formatting drift is reported precisely; do not mix a whole-repo formatting rewrite into a safety PR.

If shared Rust/API/client contracts change, run the current web tests/lint/build and mobile typecheck/tests to prove consumers remain compatible, without changing UI. Record unsupported environment checks as blocked, not passed. CI should enforce these checks on relevant paths instead of relying on an agent's local report.

### 22.4 Evidence record per task

Store task ID, base and integrated SHAs, contract version/hash, actual changed files, commands and exit results, named test assertions, executed/skipped counts, DB engine/version, migration/replay comparison, benchmark artifacts where needed, limitations, and reviewer decisions. A raw log and a structured summary should agree.

The included plan validator checks graph structure, prerequisite completion, resource conflicts, and required evidence fields. It does not prove financial correctness or replace code review. Never treat the validator's PASS as a passing product test suite.

### 22.5 Frontend-ready definition

A domain is frontend-ready only when it provides: accepted backend lifecycle, typed public schemas, safe action previews, eligibility/error reasons, immutable evidence links, tested examples for loading/empty/error/conflict/permission/approval states, idempotent mutation behavior, pagination and freshness semantics, plus required real DB/API tests. A controller can then hand the contracts to the later UX implementation agent without asking it to invent accounting semantics.

---

## 23. Final reporting and non-negotiable exclusions

After each milestone, report the exact integrated SHA; capabilities now accepted; migration status; named tests and non-skipped counts; concurrency/failpoint evidence; performance observations; incomplete blockers; tasks now eligible for parallel execution; and production features still disabled.

Do not label an entire wave complete because its tables or endpoints exist. Do not regenerate golden fixtures to hide changes. Do not mark a ledger effect committed from HTTP/tool dispatch success. Do not add placeholder successful handlers. Do not silently treat an unknown tax/currency/profile as a default. Do not deploy live money movement, make a private repository public, choose its license, or destroy financial data without explicit authorization.

The desired result is not the maximum number of modules. It is a sequence of **small, verifiable backend capabilities that can support a simple user experience without sacrificing financial truth**.

---

## 24. Sources and implementation references

### Repository sources re-read for this handoff

All code links below are pinned to the observed baseline. Re-fetch HEAD before implementation.

- **R01 — Baseline:** [main branch reference](https://api.github.com/repos/Beyon-Digital/LedgerMind/branches/main); observed commit `3e031d4e51cb1d385507b9aae432dee98e39c5ec`.
- **R02 — Runtime/invariants/test obligations:** [AGENTS.md](https://github.com/Beyon-Digital/LedgerMind/blob/3e031d4e51cb1d385507b9aae432dee98e39c5ec/AGENTS.md).
- **R03 — Ledger commit/projection behavior:** [ledger/command.rs](https://github.com/Beyon-Digital/LedgerMind/blob/3e031d4e51cb1d385507b9aae432dee98e39c5ec/apps/core/src/ledger/command.rs#L95-L270).
- **R04 — Tenant routing and commit-on-Ok wrapper:** [db/routing.rs](https://github.com/Beyon-Digital/LedgerMind/blob/3e031d4e51cb1d385507b9aae432dee98e39c5ec/apps/core/src/db/routing.rs).
- **R05 — Existing owner/workspace assumptions:** [workspaces/mod.rs](https://github.com/Beyon-Digital/LedgerMind/blob/3e031d4e51cb1d385507b9aae432dee98e39c5ec/apps/core/src/workspaces/mod.rs#L197-L270).
- **R06 — Current migration registry:** [tenant_template/src/lib.rs](https://github.com/Beyon-Digital/LedgerMind/blob/3e031d4e51cb1d385507b9aae432dee98e39c5ec/apps/core/migrations/tenant_template/src/lib.rs).
- **R07 — Commercial scaffold:** [commercial_documents migration](https://github.com/Beyon-Digital/LedgerMind/blob/3e031d4e51cb1d385507b9aae432dee98e39c5ec/apps/core/migrations/tenant_template/src/m20260922_000107_commercial_documents.rs).
- **R08 — Current modules/CORS:** [apps/core/src/lib.rs](https://github.com/Beyon-Digital/LedgerMind/blob/3e031d4e51cb1d385507b9aae432dee98e39c5ec/apps/core/src/lib.rs#L1-L105).
- **R09 — Semantic effect outcome already exists:** [copilot/tools.rs](https://github.com/Beyon-Digital/LedgerMind/blob/3e031d4e51cb1d385507b9aae432dee98e39c5ec/apps/core/src/copilot/tools.rs) and [conversations/runner.rs](https://github.com/Beyon-Digital/LedgerMind/blob/3e031d4e51cb1d385507b9aae432dee98e39c5ec/apps/core/src/copilot/conversations/runner.rs).

Other paths named in task packages must be inspected by the implementation agent at current HEAD; their mention is not a claim that every function/file was re-audited here. Earlier conversation reviews provide context but do not replace current verification.

### Official technical references checked

These references support specific transaction/locking implementation constraints, not the entire proposed architecture.

- **T01:** [PostgreSQL 16 transaction isolation](https://www.postgresql.org/docs/16/transaction-iso.html): distinguish statement snapshots from transaction snapshots; handle serialization failure by retrying the complete transaction.
- **T02:** [PostgreSQL 16 explicit locking](https://www.postgresql.org/docs/16/explicit-locking.html): verify lock compatibility and stable lock ordering for posting/close and concurrent resources.
- **T03:** [PostgreSQL 16 SELECT](https://www.postgresql.org/docs/16/sql-select.html): queue consumers may use `SKIP LOCKED`; it is not a consistent financial-reporting read strategy.
- **T04:** [PostgreSQL 16 CREATE INDEX](https://www.postgresql.org/docs/16/sql-createindex.html): concurrent index builds require a non-transaction-block execution path and explicit failure handling.
- **T05:** [SeaORM transaction documentation](https://www.sea-ql.org/SeaORM/docs/advanced-query/transaction/): transactions and configured isolation/access modes; verify signatures against the repository-pinned SeaORM version rather than copying newer APIs blindly.

No statement in this handoff certifies statutory accounting, tax filing, payment-provider acceptance, security certification, or zero-error usability. Those are explicit activation/review gates backed by deployment-specific evidence.



---

## 25. Executable work packages and dependency order

This section is generated from `execution-plan.json`. Edit the manifest and regenerate/reconcile this section together; do not maintain two conflicting schedules. All packages are initially PLANNED, not implemented. Protected-path changes are controller-owned.

| ID | Package | Must be merged/verified first | Lane |
|---|---|---|---|
| P00 | Re-baseline HEAD, protected contracts, and real test execution | None | controller |
| P01 | Lock ADRs, schemas, error vocabulary, and migration ownership | P00 | controller |
| P02 | Build real-DB race, replay, and fault-injection harness | P01 | verification |
| P03 | Organization/entity directory and multi-company provisioning | P01 | identity |
| P04 | Book/calendar/dimension and exact value-type foundation | P01 | accounting-context |
| P05 | Trusted execution context and authorization compatibility | P03, P04, P02 | security |
| P06 | Command UoW, idempotency receipts, audit, and effect identities | P05, P02 | kernel |
| P07 | Book-aware posting, period gate, and legacy projection bridge | P06, P04 | kernel |
| P08 | Outbox/inbox, leased jobs, and external-effect substrate | P06 | runtime |
| P09 | Evidence objects, provenance links, and safe context references | P06 | evidence |
| P10 | Policy, shared approval, WorkItem and action-preview engine | P06, P08, P09 | workflow |
| P11 | Resumable legacy backfill and compatibility activation | P07, P10, P03 | migration-controller |
| P12 | Foundation acceptance gate | P02, P11, P08, P09 | integration-review |
| C01 | Parties, roles, catalog, terms and beneficiary revisions | P12 | commercial |
| C02 | Shared document calculator, numbering and immutable issue kernel | C01 | commercial |
| C03 | Accounts receivable and customer open-item lifecycle | C02 | receivables |
| C04 | Accounts payable and bill approval lifecycle | C02 | payables |
| C05 | Payment recording/intents and locked allocation primitive | C03, C04 | settlements |
| C06 | Credits, refunds, corrections and reversal integration | C05 | settlements |
| C07 | Issued-document render and reliable email delivery | C02, P08 | integrations |
| C08 | Aging, customer/vendor statements and subledger/GL tie-out | C06, C07 | reporting |
| K01 | Bank account, staged statement parsers and deduped imports | C01 | banking |
| K02 | Bounded reconciliation candidate/match engine | P12 | reconciliation |
| K03 | Reconciliation commit, sessions and non-duplicating adjustments | K01, K02, C05 | reconciliation |
| K04 | Sandbox PSP settlement/payment connector contracts | K03, C07 | integrations |
| A01 | Evidence-grounded existing Copilot and shared approval adapter | P12 | copilot |
| A02 | SME domain tools, action previews and deterministic evals | A01, C08, K03 | copilot |
| G02 | SME end-to-end backend acceptance gate | C08, K03, K04, A02 | integration-review |
| O01 | Employee expense approval and reimbursement | G02 | expenses |
| O02 | Procurement commitments and partial receipts | G02 | procurement |
| O03 | Inventory quantities, reservations and weighted-average costing | G02 | inventory |
| O04 | Procurement/stock/bill two-way and three-way matching | O02, O03 | operations-integration |
| O05 | Projects, budgets, recurring schedules and commitments | G02 | projects |
| O06 | Operational finance acceptance gate | O01, O04, O05 | integration-review |
| E01 | FX settlement, stored rates and revaluation | G02 | fx |
| E02 | Secondary books and accounting-treatment projection | E01 | accounting-books |
| E03 | Assets, prepaids, accruals and gated lease profiles | O06, E02 | schedules |
| E04 | Contracts and bounded revenue-recognition profiles | O05, E02 | revenue |
| E05 | Intercompany saga and counterpart reconciliation | E01 | intercompany |
| E06 | Consolidation runs, source manifests and eliminations | E05, E02 | consolidation |
| E07 | Close, reopen, and source-versioned control orchestration | E06, E03, E04 | close |
| E08 | Enterprise backend acceptance gate | E07, O06 | integration-review |
| X01 | Deterministic financial controls and observability | G02 | controls |
| X02 | Treasury and clearly separated cash forecasting | E01, O06, X01 | treasury |
| X03 | Temporal report snapshots and complete source lineage | G02, P09 | temporal |
| X04 | Isolated experimental scenario engine | E08, X02, X03 | simulation |
| X05 | Trusted extension/country-pack manifest and SDK | G02 | extensions |
| A03 | Controlled specialist-agent and automation profiles | E08, X01, A02 | copilot |
| R01 | Self-hosted/local operational and recovery readiness | G02 | operations |
| R02 | OSS governance, supply-chain inventory and contributor documentation | P01 | documentation |
| R03 | Production/public-release readiness review | E08, R01, R02, X05, A03, X02, X03 | release-review |

### P00 — Re-baseline HEAD, protected contracts, and real test execution
**Prerequisites:** None. **Owner:** controller. **Read:** sections 0, 1, 22.
**Allowed worker paths:** `docs/finance-os/baseline*`; `docs/finance-os/verification/*`.
**Exclusive resources:** baseline-controller.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** baseline.json with pinned HEAD, active PRs, migration heads and capability inventory; Reproducible baseline commands and actual executed/skipped test counts; CORS/route/preflight and current dependency inventory.
**Acceptance:** HEAD and dirty work recorded without overwriting unrelated work; Docker-backed tests distinguished from skipped tests; Current defects categorized as existing versus expansion-induced.
**Do not:** No code inferred from PR prose; No source-control cleanup or production changes.

### P01 — Lock ADRs, schemas, error vocabulary, and migration ownership
**Prerequisites:** P00. **Owner:** controller. **Read:** sections 2, 3, 4, 5, 6, 17.
**Allowed worker paths:** `docs/finance-os/adr/*`; `.kiro/specs/finance-os-backend/*`; `docs/finance-os/contracts/*`; `docs/finance-os/migrations.json`.
**Exclusive resources:** contracts-controller.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Approved architecture/identity/book/posting contracts and version digest; Logical schema plus precision/rounding/locking/error decisions; Task ownership, migration allocation protocol and capability maturity vocabulary.
**Acceptance:** One tenant equals one legal entity retained as initial boundary; Legacy primary-book compatibility and effect identity strategy specified; Contract schema and DAG validate; exact non-infinite resource limits recorded.
**Do not:** No parallel worker chooses its own payment/approval identity; No migration number guessed from the handoff.

### P02 — Build real-DB race, replay, and fault-injection harness
**Prerequisites:** P01. **Owner:** verification. **Read:** sections 4, 6, 22.
**Allowed worker paths:** `apps/core/tests-container/tests/finance_harness*`; `apps/core/tests/finance_properties*`; `docs/finance-os/verification/harness*`.
**Exclusive resources:** finance-test-harness.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Isolated tenant/silo fixtures and deterministic barrier/failpoint hooks; Assertion helpers for unchanged balances, receipts, events and outbox; No-Docker failure gate for mandatory financial integration jobs.
**Acceptance:** A deliberately broken fixture fails; No timing-sleep-only race proof; Repeatable fixtures preserve tenant isolation and leave no customer data.
**Do not:** No mock repositories substituted for transaction tests; No live provider calls.

### P03 — Organization/entity directory and multi-company provisioning
**Prerequisites:** P01. **Owner:** identity. **Read:** sections 5, 18, 19.
**Allowed worker paths:** `apps/core/src/finance/identity/*`; `apps/core/tests-container/tests/finance_identity*`; `docs/finance-os/proposals/P03/*`.
**Exclusive resources:** identity-model.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Catalog organization/entity/member/provisioning models; Backward-compatible tenant-to-entity mappings; Resumable multi-company provisioning replacing one-owner restriction through forward migration.
**Acceptance:** Existing membership preserved without org-wide access expansion; Concurrent creation/idempotent retry has stable IDs; Catalog/tenant partial failure remains inactive and repairable.
**Do not:** No merging legacy tenant schemas; No cross-database FK or transaction fiction.

### P04 — Book/calendar/dimension and exact value-type foundation
**Prerequisites:** P01. **Owner:** accounting-context. **Read:** sections 5, 6.
**Allowed worker paths:** `apps/core/src/finance/context/*`; `apps/core/tests/finance_context*`; `apps/core/tests-container/tests/finance_context*`; `docs/finance-os/proposals/P04/*`.
**Exclusive resources:** book-context-model.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Money/currency/quantity/rate types with checked precision; Primary book, fiscal calendar and dimension schemas; Approved default currency/profile and explicit unsupported-state errors.
**Acceptance:** No overlapping periods and exactly one active primary book; No float or silent overflow/parse fallback; Dimension/currency ownership and effective dates tested.
**Do not:** No enabling secondary books or FX before their gates; No changing functional currency after first posting.

### P05 — Trusted execution context and authorization compatibility
**Prerequisites:** P03, P04, P02. **Owner:** security. **Read:** sections 5, 6, 8, 19.
**Allowed worker paths:** `apps/core/src/finance/authorization/*`; `apps/core/tests-container/tests/finance_authorization*`; `docs/finance-os/proposals/P05/*`.
**Exclusive resources:** authorization-kernel.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Server-only resolved entity/book context and scoped role mapping; Critical operation-bound authorization claims/revocation semantics; Compatibility adapters for REST/GraphQL/local/MCP/worker entrypoints.
**Acceptance:** Wrong tenant/entity/book references cannot change routing; Catalog revocation/claim boundary is explicit and tested; New authority cannot be forged through request payload or worker recovery.
**Do not:** No broad recovery scopes; No session SET search_path or trusted client DSNs.

### P06 — Command UoW, idempotency receipts, audit, and effect identities
**Prerequisites:** P05, P02. **Owner:** kernel. **Read:** sections 6.
**Allowed worker paths:** `apps/core/src/finance/commands/*`; `apps/core/tests-container/tests/finance_commands*`; `docs/finance-os/proposals/P06/*`.
**Exclusive resources:** command-kernel.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Typed command/receipt/effect contract; Single-tenant transaction ownership with domain failure rollback; Bounded whole-transaction retry and uncertain-commit receipt lookup.
**Acceptance:** Concurrent same-key creates one effect; changed digest conflicts; Normal success=false domain result rolls back enclosing business change; Multiple book effects cannot collide with existing execution-ID uniqueness.
**Do not:** No per-domain public-service nested independent commits; No HTTP 200 equals committed.

### P07 — Book-aware posting, period gate, and legacy projection bridge
**Prerequisites:** P06, P04. **Owner:** kernel. **Read:** sections 5, 6, 18.
**Allowed worker paths:** `apps/core/src/finance/posting/*`; `apps/core/tests-container/tests/finance_posting*`; `docs/finance-os/proposals/P07/*`.
**Exclusive resources:** posting-kernel.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Validated PostingPlan using existing ledger authority; Primary book projections and legacy read/write bridge; Shared posting/close lock protocol and deterministic replay.
**Acceptance:** Every financial entrypoint enforces period state; New primary projections and legacy balances agree exactly; Unknown new command cannot succeed without projections.
**Do not:** No second writable ledger; No stale cached period check.

### P08 — Outbox/inbox, leased jobs, and external-effect substrate
**Prerequisites:** P06. **Owner:** runtime. **Read:** sections 7.
**Allowed worker paths:** `apps/core/src/finance/jobs/*`; `apps/core/tests-container/tests/finance_jobs*`; `docs/finance-os/proposals/P08/*`.
**Exclusive resources:** jobs-kernel.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Transactional outbox/inbox records and dedupe; Worker claims, lease/fencing, limits, DLQ and recovery; Typed adapter-independent external-effect state contract.
**Acceptance:** Crash between commit and publish does not lose work; Expired worker cannot overwrite new worker result; Ambiguous non-idempotent external effect never blindly retries.
**Do not:** No untracked spawn as durable ownership; No SKIP LOCKED financial totals.

### P09 — Evidence objects, provenance links, and safe context references
**Prerequisites:** P06. **Owner:** evidence. **Read:** sections 9.
**Allowed worker paths:** `apps/core/src/finance/evidence/*`; `apps/core/tests-container/tests/finance_evidence*`; `docs/finance-os/proposals/P09/*`.
**Exclusive resources:** evidence-kernel.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Existing-vault evidence/version/link models; Permission-checked typed reference resolver; Extraction provenance and retention/hold boundaries.
**Acceptance:** Foreign attachment/reference denied; Original and corrected extracted fields retained separately; Source deletion cannot cascade posted accounting facts.
**Do not:** No OCR text as system instructions; No duplicate upload silo.

### P10 — Policy, shared approval, WorkItem and action-preview engine
**Prerequisites:** P06, P08, P09. **Owner:** workflow. **Read:** sections 8, 16, 17.
**Allowed worker paths:** `apps/core/src/finance/workflow/*`; `apps/core/tests-container/tests/finance_workflow*`; `docs/finance-os/proposals/P10/*`.
**Exclusive resources:** workflow-kernel.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Declarative policy evaluator and bound approval records; Universal WorkItems with typed actions and source-derived resolution; Adapter linking existing Copilot proposals without double approval authorities.
**Acceptance:** Material payload/payee/policy change invalidates approval; Self approval/quorum/expiry rules enforced; Task completion cannot directly mutate source financial state.
**Do not:** No arbitrary code in policy; No LLM-generated authorization.

### P11 — Resumable legacy backfill and compatibility activation
**Prerequisites:** P07, P10, P03. **Owner:** migration-controller. **Read:** sections 18.
**Allowed worker paths:** `apps/core/src/finance/migration/*`; `apps/core/tests-container/tests/finance_migration*`; `docs/finance-os/rollout/*`.
**Exclusive resources:** migration-controller.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Expand/backfill/verify/activate operator; Stable legacy event/party/book mappings; Per-tenant parity reports and rollback/forward-repair runbook.
**Acceptance:** Fresh and already-migrated tenant upgrade both pass; Interrupted backfill resumes without duplicated postings; Existing event bytes/IDs and protected contracts unchanged.
**Do not:** No destructive contraction; No fabricated invoice detail from header-only rows.

### P12 — Foundation acceptance gate
**Prerequisites:** P02, P11, P08, P09. **Owner:** integration-review. **Read:** sections 22.
**Allowed worker paths:** `docs/finance-os/verification/P12/*`.
**Exclusive resources:** integration-gate.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Integrated foundation evidence and independent safety review; Capabilities enabled only for accepted foundation functions.
**Acceptance:** All foundation regression/race/migration tests executed; Local runtime and current shared clients preserved; No required DB suite skipped.
**Do not:** No downstream work before acceptance.
**Gate:** requires independent review evidence in addition to passing required tests. Downstream task execution stays blocked until accepted.

### C01 — Parties, roles, catalog, terms and beneficiary revisions
**Prerequisites:** P12. **Owner:** commercial. **Read:** sections 10.
**Allowed worker paths:** `apps/core/src/finance/commercial/master_data/*`; `apps/core/tests-container/tests/finance_parties*`; `docs/finance-os/proposals/C01/*`.
**Exclusive resources:** commercial-master-data.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Multi-role party and legacy contact mapping; Catalog/terms/account-role mappings; Protected beneficiary revision lifecycle.
**Acceptance:** No automatic fuzzy party merges; Existing contact IDs remain resolvable; Bank-detail changes invalidate relevant pending payment approvals.
**Do not:** No account-name heuristics for financial semantics.

### C02 — Shared document calculator, numbering and immutable issue kernel
**Prerequisites:** C01. **Owner:** commercial. **Read:** sections 10.
**Allowed worker paths:** `apps/core/src/finance/commercial/documents/*`; `apps/core/tests/finance_document_math*`; `apps/core/tests-container/tests/finance_documents*`; `docs/finance-os/proposals/C02/*`.
**Exclusive resources:** commercial-document-kernel.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Shared line/discount/tax/rounding engine; Draft/version/issue/correction contracts and snapshot model; Concurrency-safe document numbering and posting adapters.
**Acceptance:** AR/AP share one calculator; Issue snapshot and posting commit together; Frozen issued facts never edited in place.
**Do not:** No MAX(number)+1; No generic status=PAID write.

### C03 — Accounts receivable and customer open-item lifecycle
**Prerequisites:** C02. **Owner:** receivables. **Read:** sections 10, 11.
**Allowed worker paths:** `apps/core/src/finance/receivables/*`; `apps/core/tests-container/tests/finance_receivables*`; `docs/finance-os/proposals/C03/*`.
**Exclusive resources:** receivables-domain.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Invoice/quote/order-to-invoice bounded lifecycle; Receivable origin and control-account linkage; Disputes/collection WorkItems and detail/list APIs.
**Acceptance:** Invoice issue creates one balanced AR effect; Draft/quote does not post; Stale/duplicate issue rejected or idempotent.
**Do not:** No independent AR payment engine.

### C04 — Accounts payable and bill approval lifecycle
**Prerequisites:** C02. **Owner:** payables. **Read:** sections 10, 11.
**Allowed worker paths:** `apps/core/src/finance/payables/*`; `apps/core/tests-container/tests/finance_payables*`; `docs/finance-os/proposals/C04/*`.
**Exclusive resources:** payables-domain.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Bill intake/duplicate review/approval/posting; Payable origin and control-account linkage; Vendor statement/evidence requirements.
**Acceptance:** Unapproved policy-gated bill cannot post; Bill approval does not release money; Duplicate detector preserves ambiguous legitimate invoices.
**Do not:** No separate AP calculator or posting shortcut.

### C05 — Payment recording/intents and locked allocation primitive
**Prerequisites:** C03, C04. **Owner:** settlements. **Read:** sections 11.
**Allowed worker paths:** `apps/core/src/finance/settlements/*`; `apps/core/tests-container/tests/finance_settlements*`; `docs/finance-os/proposals/C05/*`.
**Exclusive resources:** settlement-kernel.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Payments/receipts/deposits/unapplied amounts; Immutable partial allocation/unallocation and residual projections; Prepare/approve/release intent contract, live release disabled.
**Acceptance:** Concurrent allocations cannot overspend residual; Receipts do not recognize invoice revenue twice; Recording payment never sends external money.
**Do not:** No negative outstanding balance hidden as paid; No ambiguous new-key retry.

### C06 — Credits, refunds, corrections and reversal integration
**Prerequisites:** C05. **Owner:** settlements. **Read:** sections 6, 11.
**Allowed worker paths:** `apps/core/src/finance/settlements/corrections/*`; `apps/core/tests-container/tests/finance_corrections*`; `docs/finance-os/proposals/C06/*`.
**Exclusive resources:** settlement-corrections.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Document/settlement correction commands; Credit application and refund intent linkage; Reversal eligibility and compensating effects.
**Acceptance:** Partial payment then credit preserves residual math; Double reversal cannot duplicate credit; Bookkeeping reversal does not claim bank cancellation.
**Do not:** No editing posted allocation facts.

### C07 — Issued-document render and reliable email delivery
**Prerequisites:** C02, P08. **Owner:** integrations. **Read:** sections 7, 10.
**Allowed worker paths:** `apps/core/src/finance/integrations/document_delivery/*`; `apps/core/tests-container/tests/finance_delivery*`; `docs/finance-os/proposals/C07/*`.
**Exclusive resources:** document-delivery.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Deterministic versioned PDF artifact from issued snapshot; Queued delivery/attempt evidence and retry state; Fake adapter and delivery WorkItems.
**Acceptance:** Retry reuses same document number/version; Delivery failure does not reverse invoice; No real customer email in CI.
**Do not:** No network call inside invoice transaction.

### C08 — Aging, customer/vendor statements and subledger/GL tie-out
**Prerequisites:** C06, C07. **Owner:** reporting. **Read:** sections 11, 17, 20.
**Allowed worker paths:** `apps/core/src/finance/reporting/sme/*`; `apps/core/tests-container/tests/finance_sme_reports*`; `docs/finance-os/proposals/C08/*`.
**Exclusive resources:** sme-reporting.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Cutoff-aware aging/statements; AR/AP control reconciliation; Home/money snapshot projections with source metadata.
**Acceptance:** Historical partial/credit allocations respected; Report currencies separated; Tie-out uses real snapshot and zero unsupported financial fallbacks.
**Do not:** No like-name cash/payable inference.

### K01 — Bank account, staged statement parsers and deduped imports
**Prerequisites:** C01. **Owner:** banking. **Read:** sections 12.
**Allowed worker paths:** `apps/core/src/finance/banking/*`; `apps/core/tests-container/tests/finance_bank_import*`; `docs/finance-os/proposals/K01/*`.
**Exclusive resources:** banking-import.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** CSV/OFX/QFX staged parser interfaces and explicit mappings; Source-row identity and duplicate review; Bank line commit and import WorkItems.
**Acceptance:** Re-import same source does not duplicate lines; Ambiguous equal-value rows are not silently deleted; Malformed rows and assumptions visible.
**Do not:** No import equals automatic posting.

### K02 — Bounded reconciliation candidate/match engine
**Prerequisites:** P12. **Owner:** reconciliation. **Read:** sections 12.
**Allowed worker paths:** `apps/core/src/finance/reconciliation/engine/*`; `apps/core/tests/finance_match_math*`; `docs/finance-os/proposals/K02/*`.
**Exclusive resources:** matching-engine.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Typed subject/residual/candidate contracts; Indexed deterministic 1:1, 1:N, N:1 candidate rules; Versioned tolerances and no-match truth.
**Acceptance:** Sum conservation and stable candidate IDs; Bounded search space and explicit unsupported N:N; Unknown model selection yields no match.
**Do not:** No first-candidate fallback.

### K03 — Reconciliation commit, sessions and non-duplicating adjustments
**Prerequisites:** K01, K02, C05. **Owner:** reconciliation. **Read:** sections 12.
**Allowed worker paths:** `apps/core/src/finance/reconciliation/service/*`; `apps/core/tests-container/tests/finance_reconciliation*`; `docs/finance-os/proposals/K03/*`.
**Exclusive resources:** reconciliation-service.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Atomic match allocations and session balances; Residual locks and stale version checks; Explicit fee/FX/transfer adjustment intents.
**Acceptance:** Matching posted payment creates no duplicate journal; Concurrent match cannot overconsume amount; Backdated changes invalidate affected reconciliation conclusions.
**Do not:** No generic plug-the-difference posting.

### K04 — Sandbox PSP settlement/payment connector contracts
**Prerequisites:** K03, C07. **Owner:** integrations. **Read:** sections 7, 11.
**Allowed worker paths:** `apps/core/src/finance/integrations/payments/*`; `apps/core/tests-container/tests/finance_provider_payments*`; `docs/finance-os/proposals/K04/*`.
**Exclusive resources:** payment-connectors.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** At least one deterministic sandbox/fake connector end-to-end; Verified webhook mapping and settlement normalization; Provider outcome-unknown/reconciliation handling.
**Acceptance:** Replay/out-of-order webhook cannot duplicate accounting; Accepted/submitted/settled states distinct; Live dispatch disabled absent activation approval.
**Do not:** No real money or credentials in tests.

### A01 — Evidence-grounded existing Copilot and shared approval adapter
**Prerequisites:** P12. **Owner:** copilot. **Read:** sections 9, 16.
**Allowed worker paths:** `apps/core/src/finance/copilot/grounding/*`; `apps/core/tests-container/tests/finance_agent_grounding*`; `docs/finance-os/proposals/A01/*`.
**Exclusive resources:** copilot-grounding.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Authorized bounded evidence resolver for existing domains; Scoped durable memory provenance; Compatibility bridge to generic command/approval receipts.
**Acceptance:** Prompt injection in document cannot grant tools; Every financial fact has date/currency/source; Existing EffectOutcome/cancel/recovery proofs preserved.
**Do not:** No independent agent runtime.

### A02 — SME domain tools, action previews and deterministic evals
**Prerequisites:** A01, C08, K03. **Owner:** copilot. **Read:** sections 16.
**Allowed worker paths:** `apps/core/src/finance/copilot/sme/*`; `apps/core/tests-container/tests/finance_agent_sme*`; `docs/finance-os/proposals/A02/*`.
**Exclusive resources:** copilot-sme-tools.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Accepted commercial/payment/banking read/proposal tools; Capability registry contributions and bounded results; Cash explanation and invoice/bill proposal evals.
**Acceptance:** Ask/Analyze cannot stage effects; Act binds exact approved source versions; Fake-model tests distinguished from live-model quality claims.
**Do not:** No tools for unfinished modules.

### G02 — SME end-to-end backend acceptance gate
**Prerequisites:** C08, K03, K04, A02. **Owner:** integration-review. **Read:** sections 11, 22.
**Allowed worker paths:** `docs/finance-os/verification/G02/*`.
**Exclusive resources:** integration-gate.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Invoice/receipt/bank and bill/payment/bank golden journeys; Integrated recovery/correction/tie-out/security report.
**Acceptance:** Partial/full/duplicate/reversed payments exact; No skipped DB/API proofs; Current clients compile; new shared contracts published.
**Do not:** No advancing to operations on schema-only completion.
**Gate:** requires independent review evidence in addition to passing required tests. Downstream task execution stays blocked until accepted.

### O01 — Employee expense approval and reimbursement
**Prerequisites:** G02. **Owner:** expenses. **Read:** sections 13.
**Allowed worker paths:** `apps/core/src/finance/expenses/*`; `apps/core/tests-container/tests/finance_expenses*`; `docs/finance-os/proposals/O01/*`.
**Exclusive resources:** expenses-domain.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Expense claims/receipts/policies/payables/reimbursement linkage; Duplicate and company-paid distinction.
**Acceptance:** One approved claim creates one payable; Reimbursement cannot duplicate; Rejected claims have no ledger effect.
**Do not:** No fabricated mileage/tax policy.

### O02 — Procurement commitments and partial receipts
**Prerequisites:** G02. **Owner:** procurement. **Read:** sections 13.
**Allowed worker paths:** `apps/core/src/finance/procurement/*`; `apps/core/tests-container/tests/finance_procurement*`; `docs/finance-os/proposals/O02/*`.
**Exclusive resources:** procurement-domain.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Requisition/PO/service or goods receipt lifecycle; Budget commitment hooks and partial quantities.
**Acceptance:** PO does not automatically expense; Duplicate receipt rejected/idempotent; Cancellation releases only outstanding commitments.
**Do not:** No multiple independent budget authorities.

### O03 — Inventory quantities, reservations and weighted-average costing
**Prerequisites:** G02. **Owner:** inventory. **Read:** sections 13.
**Allowed worker paths:** `apps/core/src/finance/inventory/*`; `apps/core/tests-container/tests/finance_inventory*`; `docs/finance-os/proposals/O03/*`.
**Exclusive resources:** inventory-domain.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Multi-warehouse schema, one active warehouse default; Exact movements/valuation/COGS and reservations; Explicit backdating/revaluation restrictions.
**Acceptance:** Concurrent issue cannot violate stock policy; Transfer preserves quantity/value; Failed issue rolls back stock and ledger.
**Do not:** No unreviewed FIFO/LIFO claims; No silent historical COGS mutation.

### O04 — Procurement/stock/bill two-way and three-way matching
**Prerequisites:** O02, O03. **Owner:** operations-integration. **Read:** sections 13.
**Allowed worker paths:** `apps/core/src/finance/procurement/matching/*`; `apps/core/tests-container/tests/finance_procure_to_pay*`; `docs/finance-os/proposals/O04/*`.
**Exclusive resources:** procure-to-pay-integration.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Shared matching adapters for PO/receipt/bill; Partial invoice/return/over-receipt handling.
**Acceptance:** Same receipt not billed twice beyond permitted quantity; Policy tolerance approval explicit; Inventory and AP control tie-out.
**Do not:** No reimplementation of core reconciliation.

### O05 — Projects, budgets, recurring schedules and commitments
**Prerequisites:** G02. **Owner:** projects. **Read:** sections 13.
**Allowed worker paths:** `apps/core/src/finance/projects/*`; `apps/core/tests-container/tests/finance_projects*`; `docs/finance-os/proposals/O05/*`.
**Exclusive resources:** projects-budget-domain.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Project dimension/profitability and hard budget reservations; Occurrence-keyed recurring drafts/approvals; Versioned rate/schedule changes.
**Acceptance:** Concurrent commitments cannot overspend hard budget; Retry occurrence cannot duplicate invoice; Forecast/commitments/actuals separated.
**Do not:** No billable-time equals automatic recognized revenue.

### O06 — Operational finance acceptance gate
**Prerequisites:** O01, O04, O05. **Owner:** integration-review. **Read:** sections 22.
**Allowed worker paths:** `docs/finance-os/verification/O06/*`.
**Exclusive resources:** integration-gate.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Cross-domain expense/procurement/inventory/project journeys; Exact control-account and commitment reconciliations.
**Acceptance:** Independent modules share accepted kernels; No cross-module partial commit defects; Operational capability/evidence tests pass.
**Do not:** No operations gate from UI screenshots.
**Gate:** requires independent review evidence in addition to passing required tests. Downstream task execution stays blocked until accepted.

### E01 — FX settlement, stored rates and revaluation
**Prerequisites:** G02. **Owner:** fx. **Read:** sections 14.
**Allowed worker paths:** `apps/core/src/finance/fx/*`; `apps/core/tests-container/tests/finance_fx*`; `docs/finance-os/proposals/E01/*`.
**Exclusive resources:** fx-domain.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Stored rate provenance and directional conversions; Realized/unrealized FX and versioned schedules.
**Acceptance:** Rates never refetched during replay; Partial settlement residual exact; Missing rate blocks or requires approved manual source.
**Do not:** No default 1:1 FX.

### E02 — Secondary books and accounting-treatment projection
**Prerequisites:** E01. **Owner:** accounting-books. **Read:** sections 2, 6, 14.
**Allowed worker paths:** `apps/core/src/finance/books/*`; `apps/core/tests-container/tests/finance_multibook*`; `docs/finance-os/proposals/E02/*`.
**Exclusive resources:** secondary-books.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Source-to-book treatment map; Secondary-only adjustments and multi-book batches; Book initialization workflow.
**Acceptance:** Each book balanced independently; Primary-only legacy clients unchanged; Multi-book command commits atomically within entity.
**Do not:** No duplicated source invoices or cross-entity book transactions.

### E03 — Assets, prepaids, accruals and gated lease profiles
**Prerequisites:** O06, E02. **Owner:** schedules. **Read:** sections 14.
**Allowed worker paths:** `apps/core/src/finance/assets/*`; `apps/core/tests-container/tests/finance_schedules*`; `docs/finance-os/proposals/E03/*`.
**Exclusive resources:** asset-schedules.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Versioned schedule and occurrence engine; Depreciation/disposal/prepaid/accrual linkage; Lease-profile fixtures and activation boundaries.
**Acceptance:** Schedule retry cannot repost same period; Changed assumptions preserve posted history; Unreviewed standard profiles remain disabled.
**Do not:** No universal compliance claims.

### E04 — Contracts and bounded revenue-recognition profiles
**Prerequisites:** O05, E02. **Owner:** revenue. **Read:** sections 14.
**Allowed worker paths:** `apps/core/src/finance/revenue/*`; `apps/core/tests-container/tests/finance_revenue*`; `docs/finance-os/proposals/E04/*`.
**Exclusive resources:** revenue-domain.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Contract obligations/billing/recognition separation; First explicitly bounded reviewed recognition profile; Modification and correction handling.
**Acceptance:** Billing does not imply full immediate revenue; Recognition occurrence idempotent; Cumulative recognized/deferred amounts reconcile.
**Do not:** No inferred accounting policy from LLM prose.

### E05 — Intercompany saga and counterpart reconciliation
**Prerequisites:** E01. **Owner:** intercompany. **Read:** sections 14.
**Allowed worker paths:** `apps/core/src/finance/intercompany/*`; `apps/core/tests-container/tests/finance_intercompany*`; `docs/finance-os/proposals/E05/*`.
**Exclusive resources:** intercompany-domain.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Two-sided authorized intents and durable correlation; Cross-database outbox/inbox workflow; Partial-failure recovery and compensation intents.
**Acceptance:** One-side commit visible as partial; Replay never duplicates due-to/due-from; No sender authorization impersonates receiver.
**Do not:** No fake distributed atomic transaction.

### E06 — Consolidation runs, source manifests and eliminations
**Prerequisites:** E05, E02. **Owner:** consolidation. **Read:** sections 14.
**Allowed worker paths:** `apps/core/src/finance/consolidation/*`; `apps/core/tests-container/tests/finance_consolidation*`; `docs/finance-os/proposals/E06/*`.
**Exclusive resources:** consolidation-domain.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Explicit source entity/book cutoff manifest; Separate consolidation book and mapped eliminations; Currency/ownership profile activation boundaries.
**Acceptance:** Missing/stale subsidiary cannot yield complete report; Eliminations do not alter subsidiary ledgers; Group permissions cannot expand source access.
**Do not:** No implicit globally consistent snapshot across databases.

### E07 — Close, reopen, and source-versioned control orchestration
**Prerequisites:** E06, E03, E04. **Owner:** close. **Read:** sections 5, 14.
**Allowed worker paths:** `apps/core/src/finance/close/*`; `apps/core/tests-container/tests/finance_close*`; `docs/finance-os/proposals/E07/*`.
**Exclusive resources:** close-domain.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Hard/soft close checks, evidence/signoff and actual commit gate; Reopen invalidation and locked-period behavior.
**Acceptance:** Posting/close race serializes correctly; Cached readiness cannot bypass blockers; Reopened period invalidates dependent reports.
**Do not:** No checkbox-only close.

### E08 — Enterprise backend acceptance gate
**Prerequisites:** E07, O06. **Owner:** integration-review. **Read:** sections 22.
**Allowed worker paths:** `docs/finance-os/verification/E08/*`.
**Exclusive resources:** integration-gate.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Group/book/FX/schedule/close integrated evidence; Accounting-profile review inventory and disabled profiles list.
**Acceptance:** All enterprise financial ties and failure recovery proven; Authorization tested across pooled/silo entities; Unsupported profiles explicitly unavailable.
**Do not:** No self-certification of accounting standards.
**Gate:** requires independent review evidence in addition to passing required tests. Downstream task execution stays blocked until accepted.

### X01 — Deterministic financial controls and observability
**Prerequisites:** G02. **Owner:** controls. **Read:** sections 15, 20.
**Allowed worker paths:** `apps/core/src/finance/controls/*`; `apps/core/tests-container/tests/finance_controls*`; `docs/finance-os/proposals/X01/*`.
**Exclusive resources:** financial-controls.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Versioned freshness/duplicate/residual/evidence controls; Source-driven WorkItem resolution and health APIs.
**Acceptance:** Acknowledge does not equal repaired; Stale sources cannot produce authoritative clean state; Threshold policies explain results.
**Do not:** No anomaly-only autonomous financial effects.

### X02 — Treasury and clearly separated cash forecasting
**Prerequisites:** E01, O06, X01. **Owner:** treasury. **Read:** sections 15.
**Allowed worker paths:** `apps/core/src/finance/treasury/*`; `apps/core/tests-container/tests/finance_treasury*`; `docs/finance-os/proposals/X02/*`.
**Exclusive resources:** treasury-domain.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Confirmed/scheduled/expected cash positions; Deterministic near-term forecast with assumption manifest; Suggestions routed to approved payment intents.
**Acceptance:** Expected cash not available funds; Forecast cutoff/source freshness explicit; No new money-movement bypass.
**Do not:** No guarantee on model predictions.

### X03 — Temporal report snapshots and complete source lineage
**Prerequisites:** G02, P09. **Owner:** temporal. **Read:** sections 9, 15, 17.
**Allowed worker paths:** `apps/core/src/finance/temporal/*`; `apps/core/tests-container/tests/finance_temporal*`; `docs/finance-os/proposals/X03/*`.
**Exclusive resources:** temporal-reporting.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Effective-date versus recorded-cutoff report contracts; Commit-aware book snapshot manifests and source drilldown; Legacy unknown-history boundaries.
**Acceptance:** Backdated posting changes appropriate view only; Snapshot paging retains consistent opening balances; No invented historic state for missing legacy facts.
**Do not:** No MAX(sequence) assumed committed watermark.

### X04 — Isolated experimental scenario engine
**Prerequisites:** E08, X02, X03. **Owner:** simulation. **Read:** sections 15.
**Allowed worker paths:** `apps/core/src/finance/simulation/*`; `apps/core/tests-container/tests/finance_simulation*`; `docs/finance-os/proposals/X04/*`.
**Exclusive resources:** simulation-domain.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Pinned snapshot into distinct simulation namespace; Hypothetical validated commands and diff reports; Proposals-only promotion path.
**Acceptance:** Simulation context cannot get real provider/ledger authority; Resource limits and scope isolation pass; No history merge into actual books.
**Do not:** Never a prerequisite for SME release.

### X05 — Trusted extension/country-pack manifest and SDK
**Prerequisites:** G02. **Owner:** extensions. **Read:** sections 15, 19.
**Allowed worker paths:** `apps/core/src/finance/extensions/*`; `apps/core/tests-container/tests/finance_extensions*`; `docs/finance-os/proposals/X05/*`.
**Exclusive resources:** extension-manifest.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Versioned data-only/compiled module manifest; Capability/policy provenance and compatibility tests; Disabled untrusted execution and country activation policy.
**Acceptance:** Unavailable pack not advertised; Unsupported effective dates block; No arbitrary module SQL under application credentials.
**Do not:** No worldwide compliance from directory scaffolds.

### A03 — Controlled specialist-agent and automation profiles
**Prerequisites:** E08, X01, A02. **Owner:** copilot. **Read:** sections 16.
**Allowed worker paths:** `apps/core/src/finance/copilot/enterprise/*`; `apps/core/tests-container/tests/finance_agent_enterprise*`; `docs/finance-os/proposals/A03/*`.
**Exclusive resources:** enterprise-agent-profiles.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Constrained AP/AR/close/controller profiles of same runtime; Typed durable schedule integration; Separate live-model quality evaluation harness.
**Acceptance:** Profiles cannot expand tool/role authority; Legacy automation imported disabled unless safely mapped; Provider eval uses approved synthetic data and cost caps.
**Do not:** No independent agents writing ledger projections.

### R01 — Self-hosted/local operational and recovery readiness
**Prerequisites:** G02. **Owner:** operations. **Read:** sections 18, 19, 20.
**Allowed worker paths:** `docs/finance-os/operations/*`; `apps/core/tests-container/tests/finance_operations*`; `docs/finance-os/proposals/R01/*`.
**Exclusive resources:** operational-readiness.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Backup/restore and migration rehearsal; API+workers drain/restart/health and deployment runbook; Capacity/metrics/security/secret-rotation checks.
**Acceptance:** Restore exercise succeeds on clean environment; No paid AI required for bookkeeping; Multi-instance worker fencing proven, not only SSE fanout.
**Do not:** No production activation without authority.

### R02 — OSS governance, supply-chain inventory and contributor documentation
**Prerequisites:** P01. **Owner:** documentation. **Read:** sections 19.
**Allowed worker paths:** `docs/finance-os/oss/*`; `docs/finance-os/proposals/R02/*`.
**Exclusive resources:** oss-docs.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** License/dependency inventory and explicit owner decision record; Contributor/security/versioning/upgrade guides; Public release checklist with unapproved actions disabled.
**Acceptance:** No license or visibility changed by this task; Self-host setup documented; Secrets absent from public-ready fixtures/docs.
**Do not:** No automatic publishing.

### R03 — Production/public-release readiness review
**Prerequisites:** E08, R01, R02, X05, A03, X02, X03. **Owner:** release-review. **Read:** sections 19, 22, 23.
**Allowed worker paths:** `docs/finance-os/verification/R03/*`.
**Exclusive resources:** release-gate.
**Implementation sequence:** inspect current equivalent code and accepted contracts; add failing tests; implement the smallest typed schema/service slice; submit required shared registrations to the controller; run targeted verification; integrate; run dependent contract/replay checks; attach evidence. Do not mark accepted before the integrated SHA is tested.
**Deliver:** Release-specific capability/profile/provider acceptance matrix; Compatibility/restore/security/load evidence and operator approvals; Explicit release authorization record; no automatic deployment.
**Acceptance:** Required accounting/security/provider/license reviews complete for activated scope; Unknown/deferred features disabled and disclosed; No production changes made solely by checking this gate.
**Do not:** Gate completion is not permission to send money or publish.
**Gate:** requires independent review evidence in addition to passing required tests. Downstream task execution stays blocked until accepted.
