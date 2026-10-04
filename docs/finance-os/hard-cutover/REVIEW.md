# LedgerMind implementation review — d0452d8

Review date: 4 October 2026. Reconfirmed `main` at the same SHA when preparing this PR.

- Repository: `Beyon-Digital/LedgerMind`
- Reviewed tip: `d0452d80c174571f6f34dd6354b1741764e8f8f9`
- Source build: `397fd1d21f439b16817657b840f99cdddc5a5ccf`
- Original Finance OS baseline: `3e031d4e51cb1d385507b9aae432dee98e39c5ec`
- Disposition: substantial implementation; full application parity and enterprise release readiness are NOT established.

This is the repository edition of the code-parity review, retaining all ten findings. The owner's subsequent instruction changes the remediation strategy: **hard-migrate to Finance OS and retire obsolete implementation**, rather than preserve old financial APIs indefinitely. Read [HANDOFF.md](HANDOFF.md), [ACCEPTANCE.md](ACCEPTANCE.md), and [ADR-0010](../adr/0010-finance-only-hard-cutover.md) for that superseding direction.

## Evidence and limits

The review examined actual Rust function bodies, SQL, router/startup wiring, shared client transport, tool registration, migrations, tests, and GitHub build evidence—not only planning files. It is a static code/call-path review, not a completed penetration test or accounting certification. The PostgreSQL suite, published executable, deployment-specific database changes, negative-path reproductions, and performance benchmarks were NOT independently executed in this review. Required reproductions below remain work to perform.

The binary-publication tip changes only `apps/core/bin/linux-amd64/core` from its parent and contains `[skip ci]`. The parent's [build run 37204837435](https://github.com/Beyon-Digital/LedgerMind/actions/runs/37204837435) passed its clippy, default-test, and release-build steps. That is valid evidence for those steps, not for the separate database-integration crate. No check on a binary-only skip-CI commit is not itself a defect.

Sources: [publication commit](https://github.com/Beyon-Digital/LedgerMind/commit/d0452d80c174571f6f34dd6354b1741764e8f8f9), [release workflow](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/.github/workflows/rust-release.yml).

## LM-PAR-01 — legacy posting bypasses book/period controls

**P1; release blocker. High-confidence static finding; reproduce against an activated tenant.** Original mapping: P07/P11; FIN-004/FIN-010; T027/T029/T030.

`accounting::post_journal_entry -> accounting::commit -> ledger::commit` uses the old event/projection path. It does not resolve a finance book, acquire the finance period guard, or update book-aware journals and heads. The new `finance::posting::bridge::run` does those things, but the old writer remains independently callable. Migration activation flips state flags; it does not make this old writer enter the new command boundary.

This can change legacy totals without participating in the migrated book/period/receipt model. Preserving response shapes alone does not preserve financial semantics.

**Fix under hard cutover:** retire every legacy financial writer. During the bounded transition, either block it for cutover tenants or use a temporary transport-only adapter into the sole canonical command path. The adapter has a named removal task; it is not the final architecture. After cutover, old financial endpoints must fail explicitly without invoking finance code.

**Proof:** post versus close in both lock orderings; closed-period attempts through every enabled surface; zero financial effects on denial; old routes removed after cutover; one canonical journal/effect for a valid retry.

Sources: [accounting/service.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/accounting/service.rs), [ledger/command.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/ledger/command.rs), [posting/bridge.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/finance/posting/bridge.rs), [migration/activate.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/finance/migration/activate.rs).

## LM-PAR-02 — public finance posting does not require posting authority

**P1; service-boundary authorization blocker. Not a demonstrated unauthenticated HTTP exploit.**

The exported `finance::posting::post_journal` builds an envelope without requiring `journal:post`. Envelope validation checks shape and entity/book agreement. Execution-binding verification checks confinement. The UoW accepts a supplied claim but also accepts `claim_id = None`. A resolved membership context is not equivalent to permission for this particular operation.

**Fix:** enforce capability and operation-policy checks at the public command boundary, including mandatory short-lived claims where policy requires them. The caller cannot disable claim requirements. Bind accepted authority to principal, entity, book, action, payload, policy/version, expiry, and current membership. Internal invoice/payment posting must use narrowly scoped domain authority, not require or confer unrestricted manual-journal authority.

**Proof:** permitted reader with no posting capability is denied before effects; omitted/stolen/expired/mismatched claims are rejected; revocation-versus-execution obeys the documented linearization rule; an authorized invoice can post its constrained journal without gaining manual-post permission.

Sources: [posting/service.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/finance/posting/service.rs), [commands/envelope.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/finance/commands/envelope.rs), [commands/uow.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/finance/commands/uow.rs), [authorization/resolve.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/finance/authorization/resolve.rs).

## LM-PAR-03 — generic posting can contaminate primary balances with a secondary book

**P1; book-isolation blocker.** Original mapping: E02/T105.

The generic posting bridge checks book ownership and active lifecycle, but does not require PRIMARY. It always submits `BOOK_JOURNAL_ENTRY`, which invokes the legacy primary projector. The dedicated secondary-book leg correctly uses `SECONDARY_BOOK_JOURNAL_ENTRY` instead. A same-currency secondary book exposes the distinction without an FX rejection masking it.

**Fix:** use an explicit validated book-kind dispatcher or PRIMARY-only primary helper. Preserve distinct secondary semantics, transaction amounts, functional amounts, and rate provenance. Once legacy projections are retired, enforce the same primary/secondary isolation on canonical read models.

**Proof:** generic posting to a same-currency secondary book either rejects or enters the secondary path; it never affects primary balances. Cover foreign-currency books, adjustments, opening journals, multi-book rollback, and replay.

Sources: [posting/bridge.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/finance/posting/bridge.rs), [books/legs.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/finance/books/legs.rs).

## LM-PAR-04 — planned finance HTTP APIs are not mounted

**P1; application-parity blocker.** Original scope: handoff section 17 and the accepted domain packages.

The actual router assembles workspace, GraphQL, v1, and optional local surfaces, not `/api/v2/finance/*`. A working Rust library or low-level SME tool endpoint does not replace ordinary typed finance APIs. Work items, approvals, previews, money-position reporting, and entity/book-aware domain operations must be available to the supported clients.

**Fix:** add thin typed v2 adapters over canonical services; generate or mechanically validate shared client contracts. Cover all accepted modules at their declared maturity, starting with complete SME vertical journeys. Do not invent an arbitrary SQL/command executor or duplicate business logic in adapters. Migrate clients before retiring their old contracts.

**Proof:** invoice/receipt/reconciliation and bill/approval/payment/reconciliation through the assembled server and PostgreSQL, with public read-backs, receipts, errors, permissions, and capability discovery. Tests may not call domain functions to perform the actions that the API is supposed to expose.

Sources: [lib.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/lib.rs), [api/mod.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/api/mod.rs), [api-client/index.ts](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/packages/api-client/src/index.ts).

## LM-PAR-05 — actual Copilot filters out new SME tools

**P1; functional-parity blocker.** Original mapping: A01/A02/A03; T086/T088–T090.

SME tools implement cash movement, AR/AP aging, statements, bank items, document/payment status, and previews. Low-level dispatch recognizes `sme.*`. But `RunnerEngine` calls `capabilities::tools_for`, whose registry includes only the old ledger, tax, and media names. The SME tools fail the intersection before reaching the model.

**Fix:** one executable capability registry shared by discovery, interactive runs, manual invocation, MCP, and scheduled agents. Filter by active capability, role, entity/book, and Ask/Analyze/Act mode. Keep the useful durable conversation/run engine; replace obsolete financial tool dispatch, not working durability. All effects go through the shared preview/approval/command path.

**Proof:** inspect the actual model-request tools in a durable run; invoke a permitted SME read and deliver cited facts to the next turn. Unauthorized/unactivated tools stay absent. Act produces a preview; approval is bound and rechecked before execution. A direct `sme::invoke` test alone is insufficient.

Sources: [capabilities.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/copilot/capabilities.rs), [runner.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/copilot/conversations/runner.rs), [tools.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/copilot/tools.rs), [finance/copilot/sme/mod.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/finance/copilot/sme/mod.rs).

## LM-PAR-06 — no demonstrated production host for finance queues

**P1; automation/runtime-parity blocker. High confidence from inspected startup and call sites; unpublished external hosts were not inspected.** Original mapping: P08/C07/O05/A03/R01; T033–T038.

Durable queue/outbox/inbox/effect primitives and `*_once` passes exist. Tests invoke them. The released main starts configuration, bootstrap, LM binding, and HTTP; it does not assemble the finance worker host. The inspected additional binaries are local and MCP entrypoints.

**Fix:** ship and document a supervised worker topology, allowlisted handler registry, principal re-resolution, bounded tenant concurrency/fairness, heartbeats, fencing, graceful drain, actionable failures, and health metrics. External calls never run while holding the financial transaction. Unknown external outcomes park for reconciliation.

**Proof:** documented processes progress an API-enqueued job without a test draining it; kill/restart during claim/external submission/finalization; no duplicate effects; a flooded tenant cannot starve another. Local mode needs an actual local host too.

Sources: [main.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/main.rs), [jobs/mod.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/finance/jobs/mod.rs), [jobs/worker.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/finance/jobs/worker.rs).

## LM-PAR-07 — shared SSE headers conflict with CORS

**P1 for split-origin web/API deployments.** Original mapping: T002.

The client sends `last-event-id`; the CORS allowlist omits it and `idempotency-key`. The method list omits PUT. Same-origin proxies, native clients, and curl can conceal the browser preflight failure.

**Fix:** use a reviewed explicit origins/methods/headers contract reflecting mounted operations, including reconnect and idempotency headers. Include If-Match and exposed response headers where the new contract requires them. Support PUT if the mounted API uses it; otherwise make its absence explicit rather than asserting nonexistent routes. Do not wildcard all origins.

**Proof:** actual cross-origin browser preflight and SSE reconnect, accepted writes, disallowed origins, and tenant-switch cancellation.

Sources: [lib.rs CORS](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/lib.rs), [shared SSE client](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/packages/api-client/src/sse.ts).

## LM-PAR-08 — release CI omits the separate finance DB suite

**P1; release-evidence blocker.** Original mapping: P02 and release gates; handoff section 22.3.

The workflow watches tests-container changes, but runs only `cargo test --locked` from `apps/core`. The separate manifest contains important real-DB finance proofs. Some tests use source-file inclusion and manual fixtures, which do not prove assembled-router wiring. The posting test skip helper treats any presence of `SKIP_DOCKER_TESTS` as a skip request.

**Fix:** blocking real-PostgreSQL, mounted API, worker-process, changed-client, and migration jobs; explicit executed/skipped counts; fail closed when required infrastructure is absent. Gate every publishing path on the same tested source. Add finite job/test timeouts and cancellation; no broad continue-on-error or branch-protection bypass.

**Proof:** intentionally remove DB access or set the skip flag; the mandatory gate fails, not passes. A failed DB/client/integration job prevents Linux/desktop and other relevant artifact promotion. Test default and container manifests sequentially per shared target directory.

Sources: [rust-release.yml](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/.github/workflows/rust-release.yml), [finance_posting.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/tests-container/tests/finance_posting.rs).

## LM-PAR-09 — per-account lookup and per-line insert growth

**P2; measured optimization required. Query shape confirmed; latency impact not measured.**

Posting resolves distinct accounts one query at a time and inserts journal lines in a loop. One top-level command is not constant-round-trip work.

**Fix:** bounded bulk resolution, stable ordered locks, active-state validation under appropriate locks, bounded bulk insertion, and no loss of deterministic line/effect identities. Measure 2/100/500-line postings, contention, query count, transaction duration, and query plans before/after. Do not weaken correctness for a benchmark.

Source: [posting/bridge.rs](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/finance/posting/bridge.rs).

## LM-PAR-10 — task ledgers disagree; narrowed gates do not prove original scope

**P2 process defect, with release-signoff implications.**

`TASKS.md` leaves several foundation tasks planned/in-progress while `progress.json` marks them merged_verified. Some gate documents explicitly accept library/tool coverage without the planned finance HTTP surface. These discrepancies do not prove dependency-order violations, but cannot establish completion of the original product.

**Fix:** use the new hard-cutover `tasks.json` as its sole task-state authority. Reconcile old ledgers as historical evidence, not proof of this migration. Map every review finding and accepted original domain requirement to executable tests and exact integrated SHAs. The original supplied 136-scenario matrix is a specification, not evidence of 136 executed tests; retrieve it from the project pack when reconciling coverage rather than inventing results.

Sources: [TASKS.md](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/docs/finance-os/TASKS.md), [progress.json](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/docs/finance-os/progress.json), [R03 compatibility matrix](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/docs/finance-os/verification/R03/compatibility-matrix.md).

## Implementation to preserve

The transaction UoW, durable command receipts/effects/audit, constrained tenant resolution, allocation locks and reversals, checked Decimal stock-cost math, secondary-book leg logic, approval-bound migration state machine, and durable conversation engine are valuable existing implementations. Preserve their tested behavior and improve their integration. Do not delete shared primitives just because their directory name predates Finance OS.

Sources: [AR allocations](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/finance/receivables/allocations.rs), [inventory stock math](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/finance/inventory/stock.rs), [migration activation](https://github.com/Beyon-Digital/LedgerMind/blob/d0452d80c174571f6f34dd6354b1741764e8f8f9/apps/core/src/finance/migration/activate.rs), and the kernel/run-engine files linked above.

Sandbox payment providers, unsupported accounting profiles truthfully disabled, and a deferred visual redesign are not automatically defects. Unmounted accepted APIs, an undiscoverable tool, or an unhosted worker are not equivalent to an intentionally disabled unsupported provider.

## Required decision

Implement the hard-cutover handoff before adding more modules. First close authority/book/period gaps, then expose and host the implemented architecture, migrate every supported client and persisted dependency, rehearse cutover, remove the obsolete implementation, and independently run the release gates. No production-readiness percentage is justified by this static review.
