# Hard-cutover acceptance matrix

These are required tests, **not completed results**. The review PR does not execute the Rust, database, browser, mobile, worker, or migration suites. Implement cases in the real harness and record exact final source SHA, command, environment, executed/passed/failed/skipped counts, logs and reviewer. A passing plan validator only validates the planning data.

`HC-Txx` IDs are additive hard-cutover checks. They do not replace the original accepted Finance OS domain requirements. Map original scenarios and all LM-PAR findings in `coverage.json`; a domain marked accepted must be publicly reachable at its agreed maturity and actually tested.

Use real supported PostgreSQL instances, the assembled application router/executable, and documented worker processes. Deterministic model/provider adapters are acceptable for reproducibility when labeled as simulated. Direct DB reads may verify results and isolated fixtures may seed prerequisite data; direct service calls may not secretly perform the user actions whose public integration is under test.

## Authorization and canonical accounting

### HC-T01 — operation permission is mandatory

Given an active scoped member without `journal:post`, attempts through every enabled financial entrypoint fail before any financial effect. Verify domain tables/event counts and balances unchanged; a denial audit may be written. Include a direct public-service call so transport middleware cannot mask a missing service check. A properly authorized invoice command can post its constrained journal without granting unrestricted manual-post authority. Covers LM-PAR-02.

### HC-T02 — bound claims, approvals and revocation

Missing mandatory, expired, consumed-by-another-command, cross-principal, cross-entity/book, wrong-action, wrong-payload, stale-policy/version and changed-beneficiary approvals/claims all fail closed. Race membership revocation against execution and prove the documented authorization linearization; cached context must not silently remain privileged. Valid same-command recovery retains lawful idempotency. Covers LM-PAR-02 and AI/payment integrity.

### HC-T03 — primary/secondary separation

Use same-currency PRIMARY and SECONDARY books so FX cannot hide a wrong dispatcher. Generic posting into secondary either rejects or follows the explicit secondary path; primary balances never change. Cover foreign-currency secondary, adjustment/opening journals, multi-book batch rollback, treatment-map binding and replay. Check canonical reports, not only former legacy totals. Covers LM-PAR-03.

### HC-T04 — one writer, no legacy fallback

Enumerate every financial writer from the inventory. Enabled paths converge on canonical authorization/UoW/posting. After cutover, retired REST routes, GraphQL fields, tool names, local commands and stale-client requests return retirement/unsupported errors with zero dispatch. Simulate canonical failure and confirm no fallback to old accounting or projections. Dependency checks prohibit calling raw append/projector helpers outside the approved internal boundary. Covers LM-PAR-01.

### HC-T05 — event/history replay preserves meaning

Migrate fixtures containing legacy-only, partially migrated, and already-book-aware history. Compare retained event IDs, payload fingerprints, source dates/versions, projection identities, receipts/effects and exact per-account/book/currency totals. Restart replay mid-batch; rerun it twice; neither duplicate economic events nor duplicate effects appear. Historical decoders are available only to the controlled upgrade path, not a writable legacy API. Covers LM-PAR-01 and migration.

### HC-T06 — period close and immutable posting facts

Test posting-versus-close in both lock orderings, including invoice/payment/scheduled/correction/internal-tool paths. No posting commits into a period it was not authorized to use. Closed/locked/missing periods fail before effects, reopening invalidates dependent snapshots appropriately, and the first-post functional-currency guard remains intact. Verify deterministic lock order under contention. Original T030's invariant now applies to canonical paths plus denial of retired paths.

### HC-T07 — complete money-in public journey

Through public APIs and a supported client: create/issue invoice, read frozen snapshot, record partial receipt, allocate, handle excess unapplied cash, import a bank statement, match/reconcile, read aging/statements and GL tie-out, reverse/correct, and retry the same source/key. Assert exact balances, valid transitions, evidence and stable receipts after each step. No direct domain execution by the test. Covers LM-PAR-04.

### HC-T08 — complete money-out public journey

Through public APIs: create bill, preview/approve, invalidate a stale beneficiary/amount approval, prepare and record an allowed sandbox payment, allocate, reconcile bank line, correct/reverse, and read AP/GL tie-out. Distinguish payment recording from actual provider release. A disabled live provider never reports money sent. Include duplicate external transfer and concurrent allocation races. Covers LM-PAR-04 and approval integrity.

### HC-T09 — retries and uncertain commits across migration

Disconnect after commit and before response, then recover by stable command/receipt identity. Retry before/after migration and after a client restart; committed work appears once, changed payload under the same key conflicts, and OUTCOME_UNKNOWN is never blindly resent. Preserve historical command receipts, operation namespaces and provider/source dedupe even when old routes are retired.

### HC-T10 — exact money and existing financial assertions

Port and rerun existing exact-money, rounding, tax, allocation, stock-cost and event-version tests on canonical paths. Include large values, currency precision, zero/invalid amounts, residual allocation, exhausted stock layers and overflow. No weakened expectations, new float conversion, fabricated balancing adjustments or wholesale golden regeneration to make a migration pass.

### HC-T11 — cross-scope isolation at every surface

Two organizations/entities/books in pooled schemas, silo tenants and supported local storage cannot read or mutate one another via IDs, reports, evidence/media, command recovery, GraphQL leftovers, MCP, AI tools, schedules or migration controls. Check cache keys and cancellation after a context switch. Group reporting uses explicit per-source authority, not organization membership as blanket access.

## Executable runtime, clients and providers

### HC-T12 — actual model-visible finance tools

Start a durable Ask/Analyze run using the real run engine with a scripted provider. Inspect its actual tool definitions; an authorized active `sme.ar_aging` is advertised, executed and returned as sourced structured facts to the next model turn. Unauthorized/inactive tools are absent. Persist transcript/tool results and resume after interruption. A direct `sme::invoke` call alone cannot pass this case. Covers LM-PAR-05.

### HC-T13 — Act and scheduled agents share the same gate

An interactive/MCP/scheduled Act action creates a typed preview; no financial write occurs before approved current facts bind. Execute once after approval, cancel or revoke before execution, change source version, attempt prompt/evidence injection, and replay. The same UoW, policy and receipt path is used; no private agent-only writer exists. Durable memory retains correct scope/provenance and does not become uncited financial truth.

### HC-T14 — workers progress in documented deployments

Boot the documented hosted and local/desktop process topology. Enqueue through the public interface and observe actual processing without test calls to drain functions. Kill at claim, heartbeat, external submission and finalize boundaries; restart and verify fencing, retries, dedupe and actionable dead letters. Flood one tenant and prove another progresses within configured bounds. Covers LM-PAR-06.

### HC-T15 — callback and external-effect continuity

During quiesce, valid callbacks are either durably quarantined without finance dispatch or receive a retryable non-success. Do not acknowledge lost work. Deliver duplicate/late/out-of-order callbacks across activation, reject invalid signatures, and reconcile uncertain submitted effects without regenerating provider keys. Restoring a DB must not pretend to undo an external transfer.

### HC-T16 — real cross-origin CORS/SSE contract

Exercise browser preflight from an approved separate origin, actual Last-Event-ID reconnect, idempotency headers, expected-version headers and supported write methods. Forbidden origins remain denied. PUT is tested only when the mounted contract supports it; otherwise reject it explicitly. Reconnect starts after the last durable event without duplicate dispatch. A tenant switch cancels the previous stream. Covers LM-PAR-07.

### HC-T17 — all shipped clients use the canonical API

Build/typecheck/test active web, Expo mobile and desktop/local clients plus shared packages. Demonstrate core financial read/write journeys and receipt recovery. Scan imports, generated contracts, samples and tests for legacy calls. Port useful Next.js/urql assertions before removing those trees/dependencies. Keep the existing framework/cache strategy; no second client state authority. Declare physical-device/EAS tests BLOCKED if unavailable rather than claim them run.

## Migration and deletion

### HC-T18 — fresh install and supported upgrades

Fresh tenant provisioning yields valid canonical entity/book/period state and a usable supported client with no manual SQL. Test every declared supported upgrade source, including partial/new Finance OS migrations, pooled and silo planes, and supported local data. Verify schema/FK/trigger/migration registration and historical SQL dependencies after source cleanup. Unmigrated or unsupported storage is refused safely, not silently routed to old code.

### HC-T19 — resumable checkpoints and actual restore

Interrupt preflight, quiesce, backfill, verify and activation independently. Durable checkpoints resume without duplicate rows or external side effects. Restore the complete catalog/tenant/media recovery set and verify linkage/checksums. A missing source record becomes BLOCKED/NEEDS_REVIEW. An invalid or incomplete backup cannot pass readiness. Replayed operations cannot invoke external adapters.

### HC-T20 — activation uses a consistent approved watermark

A source mutation after verification invalidates approval. Race two activators, stale catalog/tenant epochs and an old process. Only one valid canonical activation occurs; no cross-database atomicity is assumed. Partial protocol progress remains fail-closed and resumable. No writes open until all declared state/build/schema predicates agree.

### HC-T21 — old binaries and pending work cannot bypass the fence

Run an old worker/server/local client during maintenance and after cutover. A control-plane flag it does not understand is insufficient: its DB/write authority must still be denied. Drain/checkpoint known work, quarantine unknown versions, retain retry identities, and reconcile provider-submitted effects. No queued job vanishes or executes twice because a deployment changed engines.

### HC-T22 — safe post-activation failure handling

After a canonical write, inject a deployment failure. Confirm automated rollback cannot restart the old writer or erase acknowledged events. Halt affected writes and demonstrate forward recovery/receipt reconciliation. Test any approved lossless restoration protocol separately; database reset/down-migration is not the recovery policy.

### HC-T23 — legacy deletion is real and coverage survives

Every DELETE/REPLACE entry in the retirement manifest has ported tests, zero live callers, and completed removal evidence. Inspect default/feature/local/desktop build graphs and dependency/lockfiles. No hidden fallback, duplicate report/writer, legacy frontend entrypoint, pseudo-agent dispatcher or compatibility flag remains. Archived migrations/fixtures are clearly non-executable; no blanket deletion of events, audit, canonical account master or required migration SQL. Covers LM-PAR-01/10.

## Release and scope

### HC-T24 — mandatory CI cannot silently skip or publish failures

Run default and separate container manifests, mounted/public journeys, worker-process tests, migration/restore, and changed-client builds. Intentionally remove DB access and set the skip flag: mandatory gates fail. Force an integration failure and verify all relevant release publication paths remain blocked. Record exact tested source/artifact identity, execution counts and finite timeouts. No continue-on-error for required tests. Covers LM-PAR-08.

### HC-T25 — measured performance without correctness regression

Measure 2/100/500-line postings, bulk account resolution, report queries, contention, transaction duration, query plans and memory on a declared fixture/environment before/after. Assert stable IDs, exact totals, tenant bounds and sorted locks. Choose explicit budgets after measuring the baseline; do not claim an unmeasured speedup. Covers LM-PAR-09.

### HC-T26 — full accepted module coverage, not SME-only signoff

For every accepted original domain/capability in inventory, map the public/API/tool/worker path, declared maturity and executable end-to-end evidence. Include expenses/procurement/stock/projects, FX/multi-book, revenue/assets, intercompany/consolidation/close, controls/treasury/temporal/simulation/extensions at their agreed scope. A library-only accepted feature fails coverage. Previously unsupported jurisdiction/accounting/provider profiles remain truthfully disabled; no silent reduction of accepted scope and no fabricated compliance/live-provider claims.

### HC-T27 — one current plan and truthful release documentation

All ten LM-PAR findings have exact closure evidence or remain blockers. AGENTS/PRD/setup/API/client/operator docs and generated progress derive from the canonical hard-cutover ledger and describe the final architecture. Historical gate results stay historical. Release notes disclose the breaking financial API change, upgrade path, minimum compatible runtime/clients and remaining explicitly unsupported features. No milestone label or passing planning script counts as production test evidence. Covers LM-PAR-10.

## Evidence schema and signoff

Record each executed case with: acceptance ID, mapped finding/original requirement, exact source SHA, executable/artifact identity, fixture/schema/DB versions, command, result PASS/FAIL/BLOCKED, executed/passed/failed/skipped counts, evidence paths, limitations and reviewer. Artifact paths must exist in the reviewed checkout; never embed secrets, production personal records or credentials in test evidence.

The final gate reruns the matrix on the cleaned build after HC11. An independent reviewer explicitly signs the full integrated result. No required skips, unresolved financial-control P1s, unknown migration classifications, selectable legacy runtime or accepted-but-unreachable domain may remain. Production deployment and real-provider activation still require separately recorded operator authorization.
