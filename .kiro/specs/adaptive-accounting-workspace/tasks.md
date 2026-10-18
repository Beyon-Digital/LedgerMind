# Adaptive Accounting Workspace Tasks

Implementation follows dependency waves. Each task is a vertical, reviewable
slice and must append a dated Progress Log entry after verification.

## Wave 1 — foundations

### Task 1: Migrate the web runtime and adaptive shell

- status: complete
- owner: controller
- depends_on: -
- files: `apps/web/package.json`, `apps/web/vite.config.ts`, `apps/web/index.html`, `apps/web/src`, `apps/web/tsconfig.json`, `apps/web/tailwind.config.ts`, `apps/web/vitest.config.ts`, `apps/web/vitest.setup.ts`, `package-lock.json`
- requirements: R1, R2, R10, R11, R12, N1, N2, N5
- scope: large
- model: capable

Objective: replace Next runtime with a tested Vite/React Router foundation while
porting existing auth, exact-money, GraphQL, and realtime behavior.

Steps:
1. Add failing tests for runtime config, theme-before-render, viewport shell modes,
   Responsive_Surface switching, Entity_Option paging, and legacy auth/money behavior.
2. Run `npm test -w @finops/web` and confirm failures are missing Vite/router/primitives.
3. Implement Vite entry, runtime config, route shell, design tokens, theme provider,
   ResponsiveModal, EntityPicker, navigation, and public/authenticated route boundaries.
4. Port existing libraries/tests without overwriting the dirty canonical auth changes.
5. Run test, lint, format, and build through npm/Turbo.

Acceptance:
- [ ] R1/R2 — all viewport, modal, theme, and picker states are tested.
- [ ] R10/R11 — public and authenticated route shells are reachable by URL.
- [ ] R12/N5 — existing auth, money, GraphQL, and realtime tests remain green.

### Task 2: Add workspace provisioning and preferences

- status: in_progress
- owner: controller
- depends_on: -
- files: `apps/core/src/workspaces`, `apps/core/src/lib.rs`, `apps/core/src/auth.rs`, `apps/core/migrations/global_catalog/src`, `apps/core/migrations/tenant_template/src`, `apps/core/tests`
- requirements: R3, R12, N3, N4, N5
- scope: large
- model: capable

Objective: an authenticated unassigned identity can idempotently create and discover
an active Workspace with seeded accounting preferences.

Steps:
1. Add failing unit/property tests for request validation and idempotency plus a
   container test for failure/resume, user assignment, schema creation, and discovery.
2. Run targeted tests with `CARGO_INCREMENTAL=0` and confirm missing routes/migrations.
3. Implement additive catalog/tenant migrations, provisioning state machine, safe schema
   generation, canonical profile binding, default chart templates, and auth endpoints.
4. Verify default and container suites sequentially.

Acceptance:
- [ ] R3.1–R3.5 are demonstrated by named tests.
- [ ] R12 tenant routing and auth behavior remain unchanged for existing endpoints.

## Wave 2 — accounting domains

### Task 3: Deliver contacts, items, invoices, bills, credits, and payments

- status: pending
- owner: -
- depends_on: 2
- files: `apps/core/src/commercial`, `apps/core/src/api/commercial.rs`, `apps/core/src/api/mod.rs`, `apps/core/migrations/tenant_template/src`, `apps/core/tests`
- requirements: R2, R4, R12, N3, N4, N5
- scope: large
- model: capable

Objective: commercial documents progress through exact, immutable lifecycles and post
balanced effects through the native ledger.

Steps:
1. Add failing properties for totals, balanced posting, allocations, versions, and
   reversal immutability plus container happy/failure paths.
2. Implement models, migrations, validation, services, entity search, and REST handlers.
3. Run fmt, targeted tests, default tests, and clippy with `CARGO_INCREMENTAL=0`.

Acceptance:
- [ ] R4.1–R4.6 and Entity_Option behavior pass.
- [ ] All amounts use Decimal internally and four-place strings externally.

### Task 4: Deliver one-warehouse inventory costing

- status: pending
- owner: -
- depends_on: 3
- files: `apps/core/src/inventory`, `apps/core/src/api/inventory.rs`, `apps/core/src/api/mod.rs`, `apps/core/migrations/tenant_template/src`, `apps/core/tests`
- requirements: R5, R12, N4, N5
- scope: medium
- model: capable

Objective: stock documents and adjustments maintain exact non-negative quantity and
weighted-average value in the same transaction as ledger effects.

Steps:
1. Write the weighted-average/non-negative property and concurrent stock container test.
2. Implement immutable movements, locked balances, posting adapter, valuation endpoint.
3. Run targeted/default/container tests and clippy sequentially.

Acceptance:
- [ ] R5.1–R5.4 pass for arbitrary generated valid movements.
- [ ] A failed issue changes neither inventory nor ledger state.

### Task 5: Deliver statement import and reconciliation

- status: pending
- owner: -
- depends_on: 3
- files: `apps/core/src/banking`, `apps/core/src/api/banking.rs`, `apps/core/src/api/mod.rs`, `apps/core/migrations/tenant_template/src`, `apps/core/tests`
- requirements: R6, R12, N3, N4, N5
- scope: large
- model: capable

Objective: CSV/OFX/QFX statements import with preview, stable dedupe, exact splits, and
single-winner reconciliation.

Steps:
1. Add parser examples, fingerprint/reconciliation properties, and concurrent container test.
2. Implement format adapters, import state, duplicate review, transaction inbox, and commit.
3. Run targeted/default/container tests and clippy sequentially.

Acceptance:
- [ ] R6.1–R6.4 pass and malformed uploads produce contract errors.
- [ ] Re-import and concurrent reconcile never duplicate financial effects.

## Wave 3 — integrations and assistant

### Task 6: Deliver tenant-owned payments and document delivery

- status: pending
- owner: -
- depends_on: 3
- files: `apps/core/src/integrations`, `apps/core/src/api/integrations.rs`, `apps/core/src/api/mod.rs`, `apps/core/src/config.rs`, `apps/core/Cargo.toml`, `apps/core/migrations/global_catalog/src`, `apps/core/migrations/tenant_template/src`, `apps/core/tests`
- requirements: R7, R12, N3, N4, N5
- scope: large
- model: capable

Objective: configured tenants can connect Stripe/Razorpay, collect invoice payments,
render deterministic PDFs, and queue SMTP delivery without exposing secrets.

Steps:
1. Add fake-adapter tests for OAuth state, encryption, link ownership, webhook replay,
   refund posting, deterministic PDF hash, and SMTP attempt states.
2. Implement provider traits/adapters, encrypted global connection registry, webhook
   routing, payment effects, PDF storage, and SMTP worker.
3. Run all Rust verification sequentially.

Acceptance:
- [ ] R7.1–R7.5 pass using deterministic fakes.
- [ ] Provider/browser responses and logs contain no secret material.

### Task 7: Deliver durable streamed Copilot conversations

- status: pending
- owner: -
- depends_on: 3, 4, 5, 6
- files: `apps/core/src/copilot/conversations`, `apps/core/src/copilot/mod.rs`, `apps/core/src/copilot/tools.rs`, `apps/core/src/api/copilot.rs`, `apps/core/src/api/mod.rs`, `apps/core/src/config.rs`, `apps/core/Cargo.toml`, `apps/core/migrations/tenant_template/src`, `apps/core/tests`
- requirements: R8, R9, R12, N3, N4, N5
- scope: large
- model: capable

Objective: OpenRouter-backed conversations stream durably and write tools pause for a
single fresh human approval before domain dispatch.

Steps:
1. Add state-machine properties for ordered events, resume, cancel, model filtering,
   read-tool audit, and approval exactly-once semantics.
2. Implement provider-neutral OpenAI-compatible client, model catalog cache, durable SQL
   state, Redis Streams, SSE endpoints, cancellation, and tool proposal/resume flow.
3. Run mock-provider default/container tests and clippy sequentially.

Acceptance:
- [ ] R8.1–R8.6 and R9.1–R9.5 pass.
- [ ] Existing copilot delegates and command-gate tests remain green.

## Wave 4 — complete user-facing product

### Task 8: Deliver onboarding and accounting product routes

- status: pending
- owner: -
- depends_on: 1, 2, 3, 4, 5, 6
- files: `apps/web/src/features/onboarding`, `apps/web/src/features/overview`, `apps/web/src/features/sales`, `apps/web/src/features/purchases`, `apps/web/src/features/banking`, `apps/web/src/features/accounting`, `apps/web/src/features/inventory`, `apps/web/src/features/reports`, `apps/web/src/features/documents`, `apps/web/src/features/settings`, `apps/web/src/routes.tsx`
- requirements: R2–R7, R10, R11, R12, N1, N2, N5
- scope: large
- model: capable

Objective: every planned accounting route is functional against real REST contracts,
with mobile lists, desktop tables, full-page editors, onboarding, and complete states.

Steps:
1. Add failing RTL flow tests for onboarding, issue/pay invoice, bill/stock, import/reconcile,
   reports, documents, settings, errors, permissions, and mobile transformations.
2. Implement route-split feature modules and shared API/query adapters.
3. Run test/lint/format/build and Playwright responsive journeys.

Acceptance:
- [ ] R10.1–R10.5 and R11.1–R11.3 pass.
- [ ] No planned navigation item leads to a placeholder or fixture-only page.

### Task 9: Deliver the adaptive Copilot UI

- status: pending
- owner: -
- depends_on: 1, 7
- files: `apps/web/src/features/copilot`, `apps/web/src/components/app-shell`, `apps/web/src/routes.tsx`
- requirements: R1, R2, R8, R9, R10, N1, N2, N3
- scope: large
- model: capable

Objective: full-screen mobile, overlay tablet, and docked desktop Copilot supports
history, model/mode selection, streaming, smart prompts, tools, and approvals.

Steps:
1. Add failing RTL/SSE tests for all panel modes, reconnect, tool states, approval,
   cancellation, attachment compatibility, live regions, and keyboard behavior.
2. Implement thread navigation, composer, model/mode selectors, message rendering,
   smart prompts, source chips, tool timeline, and responsive approval review.
3. Run test/lint/format/build and Playwright viewport/theme journeys.

Acceptance:
- [ ] R8/R9 behaviors are available in every viewport.
- [ ] No hidden reasoning or secret provider data is rendered.

### Task 10: Redesign and prerender marketing

- status: pending
- owner: -
- depends_on: 1
- files: `apps/web/src/features/marketing`, `apps/web/src/entry-server.tsx`, `apps/web/scripts/prerender.mjs`, `apps/web/src/routes.tsx`
- requirements: R11, N1, N2
- scope: medium
- model: capable

Objective: public routes explain the real accounting/Copilot product and continue
through sign-in into self-service onboarding.

Steps:
1. Add tests for anonymous rendering, route metadata, CTA continuation, and no auth/API boot.
2. Implement product-led flat marketing pages and build-time static rendering.
3. Run build and inspect phone/desktop light/dark screenshots.

Acceptance:
- [ ] R11.1–R11.3 pass with real product copy and no placeholder sections.

## Wave 5 — system proof

### Task 11: End-to-end verification and release wiring

- status: pending
- owner: -
- depends_on: 8, 9, 10
- files: `apps/web/e2e`, `apps/web/playwright.config.ts`, `docker-compose.yml`, `docs/ui-spec.md`, `.kiro/specs/adaptive-accounting-workspace/tasks.md`
- requirements: R1–R12, N1–N5
- scope: large
- model: capable

Objective: prove the approved acceptance journeys through the static web deployment and
Rust core, document the final UI contract, and make all repo gates pristine.

Steps:
1. Add deterministic end-to-end journeys for workspace creation, invoice payment,
   stock bill/sale, statement reconciliation, and Copilot approval.
2. Update Compose to Vite dev/static conventions while preserving existing auth edits.
3. Run JS gates, default Rust tests, container tests with Docker confirmation, both
   clippy commands, golden contract tests, and `git diff --check`.
4. Append the final dated Progress Log and record any environment-gated sandbox checks.

Acceptance:
- [ ] Every acceptance journey passes at phone, tablet, and desktop where applicable.
- [ ] Frozen contracts and tenant/financial invariants remain green.

## Dependency graph

```json
{
  "waves": [
    {"id": 1, "tasks": [1, 2]},
    {"id": 2, "tasks": [3]},
    {"id": 3, "tasks": [4, 5, 6]},
    {"id": 4, "tasks": [7, 8, 10]},
    {"id": 5, "tasks": [9]},
    {"id": 6, "tasks": [11]}
  ]
}
```

## Progress Log

- 2026-09-29 — Task 7A review hardening, round 2 (PR #54): cancel_run now
  commits status + proposal staling (pending AND approved-unsettled) + the
  terminal run.cancelled event in one transaction, published via the
  engine's fanout so SSE subscribers close even for worker-less runs;
  resolve_proposal CAS additionally requires expires_at > NOW() (expired
  proposals mark `expired` and resolve Stale) and re-checks the run is
  still awaiting_approval immediately before dispatch so a cancelled run
  can never see its write execute; step budget counts model turns via
  durable ai_runs.steps_used (a multi-call turn no longer over-counts);
  rolling summary advances a durable watermark
  (ai_conversations.summary_through_message_id) folding only unsummarized
  messages outside the tail — middle history can no longer be skipped or
  refolded; recover_once unmarks a schema when its sweep fails so recovery
  retries on the next request; start_run validates model_id against the
  provider's advertised catalog (lm::catalog_model_ids) instead of trusting
  any name as a deployment selector; message.completed is emitted only when
  the Completed CAS wins (a cancelled run never publishes an answer);
  calls after a parked write in the same turn persist as denied
  call/result pairs so resumed transcripts stay balanced; SSE closes when
  the run is terminal with nothing left to replay (reconnect-at-terminal)
  and the fanout drops a run's channel once its terminal event is out.
  E2E pass on the result (hosted provider → live LM): conversation,
  atomic cancel (stale proposal + run.cancelled in one tx), CAS 409 on
  stale resolve, SSE backlog-drain close, SIGKILL recovery, SPA turn —
  all green; also fixed tax_report's tool schema missing the
  type:object envelope (strict providers rejected the tools array).
- 2026-09-29 — Task 7A review-hardening pass (PR #54 findings, all 18
  addressed): proposal resolution CAS now requires run status
  awaiting_approval and cancel_run stales pending proposals in the same
  commit; run+message share one commit point (idempotent retries cannot
  duplicate the user turn); SSE subscribes before replay, pages the durable
  backlog unbounded, resyncs from SQL on broadcast lag/close, 404s unknown
  runs, and ends on terminal events; rolling summary folds the oldest
  window outside the 20-message tail; tool dispatch matches the
  mode-filtered capability list so non-act runs can never stage writes
  (TOOL_DENIED); step/tool-call budgets derive from durable counts and
  token usage accumulates on ai_runs.tokens_used; each provider call is
  bounded by the run deadline; cancelled runs emit run.cancelled not
  run.completed; run.failed emits exactly once; ai_tool_calls persists the
  provider call id so post-approval resumes emit a legal tool_result;
  model_id drives build_lm_for_model (azure deployment / hosted model);
  lazy per-schema restart recovery sweeps queued→re-execute,
  running→failed interrupted, approved-unsettled→failed+resume (never
  re-dispatches). New container proofs: ask-mode write denial,
  cancel-stales-proposals, retry message dedup (9/9 copilot_runs, 18/18
  suite, lib 113, clippy ×2 clean).
- 2026-09-29 — Task 7A durable Copilot runtime foundation (handoff Phase 2):
  tenant-template migration m20260929_000111 adds ai_conversations,
  ai_messages, ai_runs, ai_run_events (run_id,sequence PK — ordered replay
  source of truth), ai_tool_calls, ai_write_proposals; owner ACL enforced
  in every store statement. RunnerEngine drives a dsir CallerManaged loop:
  READ tools execute inline with TOOL_INVOKED audit; Mutation/ExternalEffect
  tools (explicit ToolSpec.effect, never inferred) create WriteProposals,
  park the run awaiting_approval, and stop — no ledger write before
  approval; resolve is CAS pending->approved|rejected (exactly-once under
  concurrent approvals, proven by a tokio::join! double-approve), then
  scope re-check, dispatch through the tool gate, settle, resume.
  Budgets (deadline/step/tool/token), cancellation to terminal state,
  rolling summary above SUMMARY_THRESHOLD with recent CONTEXT_MESSAGES
  verbatim. Additive REST: conversations CRUD+list, runs
  start/get/cancel, proposals approve/reject, GET run events as JSON or
  SSE (Last-Event-ID over after_sequence; SQL replay canonical, chained
  into in-process Fanout deduped by sequence — Redis Streams is the
  documented swap point), provider-aware model catalog, capability
  registry (no false capability claims). EXPLAIN ANALYZE evidence:
  owner keyset, runs list, events_after tail, pending-proposal lookup,
  messages page, and idempotent run lookup all resolve to index-only or
  index scans (idx_ai_conversations_owner_updated,
  idx_ai_runs_conversation aligned to ORDER BY, pk_ai_run_events,
  idx_ai_write_proposals_pending, idx_ai_messages_conversation,
  idx_ai_runs_idempotency). Proofs: 7 new container tests over a
  scripted dsir::TestCompletionModel (ordered gap-free events, gate +
  exactly-once approve + resume, reject writes nothing, read-tool audit
  count, idempotency-key dedup, terminal cancel, owner scoping);
  full container suite 16/16, lib 111, clippy -D warnings both crates.
  Remaining for 7B+: Redis Streams fanout for multi-process scale,
  eval-suite expansion, OpenRouter live provider wiring.
- 2026-09-29 — Copilot runtime review round 3 (crash/cancel/concurrency):
  approval-dispatch vs cancel serialized on a per-run Postgres advisory
  lock — `cancel_run` takes `pg_advisory_xact_lock` first in its commit tx,
  the resolver holds the matching `pg_advisory_lock` on a dedicated
  connection across run-status re-check + `tools::invoke` + settle, so a
  cancel either commits before the re-check (→ stale) or waits until the
  authorized write settles — never interleaved; terminal text answer now
  lands via `append_assistant_and_complete` (message + `completed` + events
  in ONE live-guarded transaction — a cancelled run retains no answer);
  summary fold guarded by `fold_summary_cas` (summary + watermark compared
  against the observed pair, one retry on a lost CAS); `recover_after_boot`
  carries each stranded item's `owner_user_id` and re-executes/resumes under
  a per-owner context with EMPTY scopes (recovery never lends requester
  privileges); proposal expiry marking scoped to the owning conversation;
  restart-resume transcript says outcome-not-recorded rather than claiming
  non-execution; `context_refs`/`attachment_ids` require JSON arrays;
  stored `model_id` re-validated against the live catalog before
  execution; denied-call tool_results persisted for resume rebuild; SSE
  emits only `seq == last+1` on the live path (larger sequences drop to
  SQL replay, dupes skipped) and `rx.recv()` is bounded by a 2s poll that
  re-reads durable SQL — cross-process commits and terminal checks become
  authoritative. Proofs: 5 new container tests (non-array refs, owner-scoped
  expiry, cross-owner recovery resume, cancelled-run append rejection,
  summary CAS) — 16/16 suite, lib 113, clippy -D warnings both crates.
- 2026-09-29 — Copilot performance/correctness hardening (handoff Phases 0–1):
  session-owner enforcement with server-assigned turn indexes under a
  FOR UPDATE session lock; advisory-only chat (no client-triggered writes);
  reconciliation ranking by explicit candidate id — unknown/malformed output
  resolves to no-match, never the first candidate; bounded pending-suggestions
  SQL; journal-projection upsert consumes RETURNING id (one fewer round trip);
  balance-sheet current_balance fast path when as_of is unset; single-transaction
  general ledger with a bounded page; tenant-wide keyset ledger + overview
  aggregates + media (created_at,id) keyset/stats + RETURNING inserts; tax-pack
  bulk role-account fetch, bulk conflict preflight, preloaded code-owner map,
  and relevant-codes-only resolve; ResolvedTenant catalog rows cached 30s with
  explicit provisioning invalidation; request-scoped query-count/timing
  instrumentation surfacing as x-query-count/x-db-ms headers; forward-only
  m20260929_000110 adds keyset composites and drops two UNIQUE-duplicate
  indexes. Web: explicit active-workspace module persists x-tenant-id on every
  scoped request, aborts in-flight calls on switch, and reloads keyed views;
  overview replaced per-account fan-out with one aggregate call; financial
  .catch(()=>[]) removed. Task 7's durable runtime lands separately as Task 7A.
- 2026-09-29 — Task 7B P0 execution safety (hardening brief F–L, PR #54):
  ai_executions receipt persisted before any effect dispatch (effect_kind,
  idempotency_key, state, provider_reference, recovery_disposition);
  claim_execution CASes proposal+run into execution-owned state under
  pg_advisory_xact_lock shared with cancel — whichever commits first wins,
  so cancel after claim is 409 write_in_progress, never a false
  prevention claim; record_execution is idempotent (replay returns
  fresh=false, no event re-emit/re-resume); fail_run emits run.failed only
  on a winning CAS; post-inference run re-check before any tool staging;
  recovery dispositions honor receipts — gate-dispatched retries via the
  ledger's execution_id dedupe (exactly-once), unproven
  internal/external effects go execution_unknown for operator resolution,
  committed receipts replay lost settles; expired proposals resume their
  run with an expiry tool_result (no forever-parked runs); retry/replay
  spawns use gate_owner_ctx (write scopes justified by the receipt).
  ai_write_proposals.status widened VARCHAR(15)->24 for
  'execution_unknown'. Proofs: 9 new failpoint/concurrency tests —
  blocking OpenAI-stub barrier for cancel-during-inference, VARCHAR
  failpoint for park atomicity, advisory-lock orderings for
  claim-vs-cancel — 25/25 copilot_runs, full container suite, lib 113,
  clippy -D warnings both crates, schema_diff updated.
- 2026-09-29 — Review-hardening wave 1 (deep-history ledger + Vite data
  layer): per-account keyset page `GET /api/v1/ledger/{number}/page` —
  newest window first, chronological rows, `next_cursor` walks
  (posted_at,id) backward, `opening_balance` aggregated over all omitted
  older entries so running balances stay exact; forward-only
  m20260929_000112 adds idx_ledger_account_posted_id (account_id, posted_at,
  id) — EXPLAIN-proven bounded Index Scan Backward with the keyset
  predicate as Index Cond (container test: 610 rows, 4-page walk,
  no-sort/no-OFFSET plan, selective second account). Legacy report preserved
  for report/caller compat. Web: accountLedgerPage + mediaPage single-page
  calls replace the media() 10k-row walk; Documents uses
  @tanstack/react-query useInfiniteQuery under a tenant-scoped key + a
  QueryClientProvider (the approved data-layer foundation — NOT Relay);
  AccountDetailPage loads older pages on demand; x-query-count semantics
  documented accurately (counted-helper statements inside track, a lower
  bound — not a full request profile).
- 2026-09-21 — Approved product plan translated into EARS requirements, architecture,
  typed interfaces, vertical tasks, and dependency waves. Implementation branch:
  `codex/adaptive-accounting-workspace`.
- 2026-09-21 — Vite runtime, theme bootstrap, adaptive shell, responsive surfaces,
  route-level accounting workspace, PKCE callback, onboarding form, and
  searchable EntityPicker implemented. Web verification: 48 files, 241 tests,
  Vite build, lint, and TypeScript check passed.
- 2026-09-21 — Workspace provisioning migrations, idempotent owner flow,
  invitation acceptance, preferences concurrency guard, REST perimeter routes,
  and anonymous-auth regression tests implemented. Targeted workspace tests:
  3 passed.

- 2026-09-29 — Wave 4 (brief B): Vite data layer on @tanstack/react-query —
  tenant-scoped workspaceKeys hierarchy, per-domain stale times, useMutation
  writes with targeted domain invalidation (journal post dirties
  overview/accounts/ledger/reports only), useInfiniteQuery for account-ledger
  and media cursors, structured ApiError kinds, CallOptions.signal propagated
  from the query manager into fetch, bindWorkspaceCache wiping all
  tenant-scoped cache on workspace switch/sign-out (A never renders in B,
  including responses aborting mid-switch). useLiveData + the global
  "ledgermind:data-changed" broadcast removed; 9 new isolation/invalidation
  tests; AGENTS.md documents the retained legacy contract-test trees (B10).

- 2026-09-29 — Wave 5 (brief §S): typed Copilot client + hooks — copilot-api.ts
  (conversations list/get/create, run start/get/cancel with 409
  write_in_progress mapping, proposal approve/reject, model + capability
  catalogs); copilot-events.ts fetch-SSE subscriber (sequence dedupe,
  after_sequence/Last-Event-ID reconnect, verified-terminal exit, abort-safe
  post-switch); copilot-hooks.ts tenant-scoped queries + mutations +
  useRunEvents. accounting-api request layers exported (requestJson +
  apiFetch streaming). 11 new tests; 266 web total green.

- 2026-09-29 — Wave 6 (brief §R): deterministic eval suite + perf bench —
  copilot_evals.rs runs a 35-case matrix over a scripted
  dsir::TestCompletionModel in ONE shared container fixture (spawned cases,
  non-cascading failures): tool selection/argument fidelity, read-only
  refusal of writes, Act-mode proposal staging (journal + tax_code),
  proposal expiry sweep + resume, cancellation, budgets, provider
  malformed/empty outputs, multi-tool turns, wrong-account reconciliation
  honesty (no fabricated figures — wire-level check that tool results reach
  the next provider turn verbatim via last_request). perf_bench.rs proves
  constant statement counts per ledger page at depth (first == depth-20
  page, <=6 stmts; overview <=8) with db_ms timings printed. 35/35 cases
  green in ~5s; full container suite green; clippy -D warnings.

- 2026-09-29 — Stacked-hardening brief round 2 (P0/P1/items 6-9): on #54 —
  EffectOutcome (Succeeded/Failed/Denied/Ambiguous) replaces invoked==true
  so a GateOutcome success=false never settles committed (receipt failed /
  domain_rejected, proposal+tool failed, no proposal.executed, real failure
  fed to the model) in BOTH normal dispatch and recovery retry;
  recovery_scopes(tool) replaces the blanket write-scope grant with
  read-scopes + exactly required_scope(stored tool); context_refs /
  attachment_ids typed (Vec<ContextRef>/Vec<Uuid>, malformed shapes rejected
  at deserialization; stored for audit — resolution documented follow-up).
  On #55 — subscribeRunEvents reconnects on transient failures
  (fetch/reader exceptions + 502/503/504) with bounded exponential backoff
  and after_sequence + Last-Event-ID cursors, terminates on 401/403/404;
  tenants key moved to ["session","tenants"] (switch wipes only ["lm"],
  sign-out clears both scopes); cancelRun returns writeInProgress only for
  a VALIDATED run on a 409 write_in_progress body (malformed/non-JSON 409 →
  ApiError conflict). Tests: 2 gate-rejection proofs (normal + recovery),
  least-privilege unit test, ref-bounds test, reader-throw reconnect dedupe,
  503/network recovery, 401/403 terminate, malformed-409 conflict,
  session-vs-switch cache isolation. Full suite: 27/27 copilot_runs, lib
  114, 38/38 evals + perf bench on the stack, 275 web tests, clippy x2,
  eslint/tsc/prettier/vite build green.
- 2026-09-29 — Live OpenRouter pass (hosted provider, openrouter/free): runs
  path verified end-to-end (read tool call, staged write proposal,
  approve→executed→exactly-once ledger write, 409 on re-approve, reject→no
  write, honest domain declines). Found+fixed: legacy /chat hard-failed on
  transient provider flakes (free-tier upstreams + malformed signature
  markup Parse errors) — engine now does bounded retry_transient (5
  attempts, is_retryable-gated, warn-logged) on chat/suggest/reconcile;
  copilot.tsx send became single-flight (ref guard + disabled chips).
  Live result: 10/10 chat calls pass.

2026-09-29 — Missing-UI fill + merge prep: sidebar gains a real workspace-switcher dropdown and an account menu (settings/sign-out); Customers + Vendors surfaces now run live CRUD over the new tenant-scoped /api/v1/contacts REST (kind-filtered list, create/edit modal, soft deactivate); copilot panel fetches + renders the persisted session thread per-tenant with a New-conversation reset. Verified: container test (contacts CRUD + isolation), tsc, eslint, prettier, 277 web tests, vite build, live curl CRUD walk.

## 18 October 2026 — Copilot workspace continuation

Progress: the [canonical implementation handoff](../../../docs/engineering/desktop-workspace/handoff.html) is the canonical task and verification record for this continuation (T-04, T-05). Implementation and local checks are recorded separately from pending native/real-PostgreSQL acceptance. This pointer does not update the independent hard-cutover program ledger or claim unexecuted release proof.
