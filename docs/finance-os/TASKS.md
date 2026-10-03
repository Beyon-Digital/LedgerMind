# Finance OS — Task Ledger (canonical)

Single source of truth for work-package state. Mirrors `execution-plan.json`
(the DAG) + `progress.json` (machine-readable state). **Only the controller**
sets `merged_verified`. Update this file in the same PR as the work.

States: `planned → ready → in_progress → review → merged_verified`
(plus `blocked`, `deferred`). Only `merged_verified` satisfies a dependency.
A gate task additionally needs explicit approval evidence (`gate_approval` in
`progress.json` → `evidence`).

Baseline: `3e031d4e51cb1d385507b9aae432dee98e39c5ec` (main, post-#57)
Integration branch: `finance-os/integration` — all task PRs target it.

Validate: `python docs/finance-os/verify_execution_plan.py --state docs/finance-os/progress.json --ready`

## Milestone gates

| Gate | Meaning | Deps |
|---|---|---|
| P12 | Foundation accepted: migrated tenants, confinement, primary-book parity, periods, receipts, jobs, evidence, workflow | P02, P11, P08, P09 |
| G02 | SME backend accepted: invoice→receipt→bank-match and bill→payment→bank-match journeys | C08, K03, K04, A02 |
| O06 | Operations accepted: expenses/procurement/inventory/projects reuse kernels | O01, O04, O05 |
| E08 | Enterprise accepted: FX, secondary books, schedules, intercompany, consolidation, close | E07, O06 |
| R03 | Release readiness (scoped SME release may be reviewed after G02+R01+R02) | E08, R01, R02, X05, A03, X02, X03 |

## Work packages

| ID | Package | Lane | Deps | State | Branch/PR | Integrated SHA | Evidence |
|----|---------|------|------|-------|-----------|----------------|----------|
| P00 | Re-baseline HEAD, protected contracts, real test execution | controller | — | merged_verified | finance-os/integration | 7789f21 | baseline.json (122 unit + 39 real-DB, 0 skip; clippy clean) |
| P01 | Lock ADRs, schemas, error vocabulary, migration ownership | controller | P00 | merged_verified | finance-os/integration | 7789f21 | adr/ 0001-0009, contracts/v1, migrations.json |
| P02 | Real-DB race, replay, fault-injection harness | verification | P01 | merged_verified | devin/p02-finance-harness (PR #60) | merged | harness/ + 18 tests, CI green |
| P03 | Organization/entity directory + multi-company provisioning | identity | P01 | merged_verified | devin/p03-identity-directory (PR #62) | ef6297e | finance/identity + migrations 000003/000115 |
| P04 | Book/calendar/dimension + exact value types | accounting-context | P01 | merged_verified | devin/p04-book-context (PR #61) | 762edba | finance/context + migration 000114; pub mod finance wired |
| P05 | Trusted execution context + authorization compatibility | security | P03, P04, P02 | in_progress | — | — | — |
| P06 | Command UoW, idempotency receipts, audit, effect identities | kernel | P05, P02 | planned | — | — | — |
| P07 | Book-aware posting, period gate, legacy projection bridge | kernel | P06, P04 | planned | — | — | — |
| P08 | Outbox/inbox, leased jobs, external-effect substrate | runtime | P06 | planned | — | — | — |
| P09 | Evidence objects, provenance links, safe context refs | evidence | P06 | planned | — | — | — |
| P10 | Policy, shared approval, WorkItem, action-preview engine | workflow | P06, P08, P09 | merged_verified | pr-68 + 9fcc3cb | container 180/0/0, default 160/0, clippy clean | 000120 |
| P11 | Resumable legacy backfill + compatibility activation | migration-controller | P07, P10, P03 | merged_verified | pr-69 + 5d82482 | container 188/0/0, default 160/0, clippy clean | 000121 |
| P12 | **Foundation acceptance gate** | integration-review | P02, P11, P08, P09 | merged_verified | pr-70 + 466b5ec | **ACCEPT** — independent re-run 160/0/0 + 188/0/0, boot+clients green | — |
| C01 | Parties, roles, catalog, terms, beneficiary revisions | commercial | P12 | merged_verified | pr-71 + 2d9f9b1 | container 200/0/0, default 160/0, clippy clean | 000122 |
| C02 | Shared document calculator, numbering, immutable issue | commercial | C01 | merged_verified | pr-76 + 570702e + e369ece + 9ed128c + 83174a2 | container 217/0/0, default 194/0, clippy clean | 000125-000126 |
| C03 | AR + customer open-item lifecycle | receivables | C02 | merged_verified | pr-77 + merge + 3c62fad + review-3 50cec2e + review-4 db35ee0 | container 252/0/0, default 195/0, clippy clean | 000127 |
| C04 | AP + bill approval lifecycle | payables | C02 | merged_verified | pr-78 + merge + db2746b | container 269/0/0, default 195/0, clippy clean | 000128 |
| C05 | Payment recording/intents + locked allocation primitive | settlements | C03, C04 | merged_verified | pr-80 + merge + acfd719 | container 293/0/0, default 195/0, clippy clean | 000130 |
| C06 | Credits, refunds, corrections, reversal integration | settlements | C05 | merged_verified | pr-81 + merge ee81785 + wiring 3bd1e72 | container 307/0/0, default 195/0, clippy clean | 000131 |
| C07 | Issued-document render + reliable email delivery | integrations | C02, P08 | merged_verified | pr-79 + merge + 9b14254 | container 280/0/0, default 195/0, clippy clean | 000129 |
| C08 | Aging, statements, subledger/GL tie-out | reporting | C06, C07 | merged_verified | pr-83 + wiring 7e1bb28 | container 349/0/0, default 195/0, clippy+fmt clean | — |
| K01 | Bank accounts, staged statement parsers, deduped imports | banking | C01 | merged_verified | pr-74 + 5a3acb8 + f0e3223 | container 214/0/0, default 167/0, clippy clean | 000124 |
| K02 | Bounded reconciliation candidate/match engine | reconciliation | P12 | merged_verified | devin-63cade50 | pr-72 | 2cc698e |
| K03 | Reconciliation commit, sessions, non-dup adjustments | reconciliation | K01, K02, C05 | merged_verified | pr-82 + merge e86679b + wiring e12fd7b | container 318/0/0, default 195/0, clippy clean | 000132 |
| K04 | Sandbox PSP settlement/payment connector contracts | integrations | K03, C07 | merged_verified | pr-84 + wiring 7e1bb28 | container 349/0/0, default 195/0, clippy+fmt clean | 000133 |
| A01 | Evidence-grounded Copilot + shared approval adapter | copilot | P12 | merged_verified | devin-ee969b38 | pr-73 | be4fc20 |
| A02 | SME domain tools, action previews, deterministic evals | copilot | A01, C08, K03 | merged_verified | pr-85 + wiring 48c0e06 | container 358/0/0 (worker), lib 125/0/0, clippy+fmt clean | — |
| G02 | **SME end-to-end backend acceptance gate** | integration-review | C08, K03, K04, A02 | merged_verified | pr-86 (docs-only) + merge 0aa79ad | 195/0/0 default, 358/0/0 container, clippy+fmt clean, vitest 276, golden 2/0; journeys zero GAPs | — |
| O01 | Employee expense approval + reimbursement | expenses | G02 | planned | — | — | — |
| O02 | Procurement commitments + partial receipts | procurement | G02 | planned | — | — | — |
| O03 | Inventory quantities, reservations, weighted-avg costing | inventory | G02 | planned | — | — | — |
| O04 | Procurement/stock/bill 2-way + 3-way matching | operations-integration | O02, O03 | planned | — | — | — |
| O05 | Projects, budgets, recurring schedules, commitments | projects | G02 | planned | — | — | — |
| O06 | **Operational finance acceptance gate** | integration-review | O01, O04, O05 | planned | — | — | — |
| E01 | FX settlement, stored rates, revaluation | fx | G02 | planned | — | — | — |
| E02 | Secondary books + accounting-treatment projection | accounting-books | E01 | planned | — | — | — |
| E03 | Assets, prepaids, accruals, gated lease profiles | schedules | O06, E02 | planned | — | — | — |
| E04 | Contracts + bounded revenue-recognition profiles | revenue | O05, E02 | planned | — | — | — |
| E05 | Intercompany saga + counterpart reconciliation | intercompany | E01 | planned | — | — | — |
| E06 | Consolidation runs, source manifests, eliminations | consolidation | E05, E02 | planned | — | — | — |
| E07 | Close, reopen, source-versioned control orchestration | close | E06, E03, E04 | planned | — | — | — |
| E08 | **Enterprise backend acceptance gate** | integration-review | E07, O06 | planned | — | — | — |
| X01 | Deterministic financial controls + observability | controls | G02 | planned | — | — | — |
| X02 | Treasury + clearly separated cash forecasting | treasury | E01, O06, X01 | planned | — | — | — |
| X03 | Temporal report snapshots + complete source lineage | temporal | G02, P09 | planned | — | — | — |
| X04 | Isolated experimental scenario engine | simulation | E08, X02, X03 | planned | — | — | — |
| X05 | Trusted extension/country-pack manifest + SDK | extensions | G02 | planned | — | — | — |
| A03 | Controlled specialist-agent + automation profiles | copilot | E08, X01, A02 | planned | — | — | — |
| R01 | Self-hosted/local operational + recovery readiness | operations | G02 | planned | — | — | — |
| R02 | OSS governance, supply-chain inventory, contributor docs | documentation | P01 | merged_verified | devin/r02-oss-docs (PR #59) | a9fe36b | oss/ + proposals/R02 |
| R03 | **Production/public-release readiness review** | release-review | E08, R01, R02, X05, A03, X02, X03 | planned | — | — | — |

## Rules of engagement (summary — handoff §3 is normative)

- One controller + at most 4 concurrent implementation lanes.
- Separate branch per task off `finance-os/integration`; draft PR back to it.
- Workers never edit controller-owned paths (`execution-plan.json` →
  `controller_owned_paths`); they submit integration fragments under
  `docs/finance-os/proposals/<TASK>/`.
- Migration IDs are allocated by the controller via `migrations.json`; workers
  author proposal migrations and request an ID.
- `merged_verified` requires: reviewed code merged to `finance-os/integration`,
  named tests passed on the integrated SHA, migration/replay evidence where
  relevant, no required suite skipped, API matches locked contract.
- Stop conditions (handoff §19.5) → state `blocked` + report; never disable a
  failing test to proceed.

## Progress log

| Date (UTC) | Entry |
|---|---|
| 2026-10-03 | C08 + K04 merged_verified (pr-83/pr-84 + controller wiring 7e1bb28). C08: SME reporting — AP/AR aging, customer/vendor statements, control tie-out, money snapshot; read-only lane, zero new tables; wiring = `pub mod reporting;` + `reporting/mod.rs`. K04: sandbox PSP connector contracts — provider_connections/dispatches/events/settlement_reports+lines; dispatch state machine with leased fenced transitions; signed-webhook materialization drives C05 money moves via inbox dedupe; mismatches park to WorkItems. Controller: migration 000133; `pub mod payments;`; schema_diff +5 provider_* tables; fmt on payments subtree. Suite 195/349, clippy+fmt clean. A02 now ready; workers ca2cf6f5 + d59ab29d terminating. |
| 2026-10-03 | K03 merged_verified (pr-82 + merge e86679b + wiring e12fd7b: recon sessions bind account+window+assertions w/ live member attach + resumable checkpoints; candidates persist PROPOSED keyed UNIQUE(session_id,candidate_id) — rejected/reversed pairings dedupe not respawn; commit books ONLY via C05 commands inside one uow tx; `(bank.statement_line, source_row_key)` provider claim makes re-runs book zero money events; committed undo = allocation reversal via `payments::reverse` (payment stays RECORDED, residual parks unapplied); adjustments post real journals w/ own evidence + UNIQUE(entity,line,classification); close requires PENDING=0 + balance tie; one-open-per-account partial unique; CLOSED→STALE trigger on late window lines). Controller: migration 000132 (worker's 000131 request superseded by C06); `pub mod service;`; schema_diff +7 recon_* tables; fmt on service subtree. In flight: C08 (ca2cf6f5); K04 ready. Suite 195/318, clippy+fmt clean. |
| 2026-10-03 | C05 merged_verified (pr-80 + merge + acfd719: payments/receipts/unapplied cash + locked allocation + prepare/approve/release intents + provider dedupe; migration 000130). Same push carried the flaky-posting root fix 8dfdd46 — stamped-profile lanes now take `lock_profile_key_share` at the identical order position as stamping lanes' FOR UPDATE, so the post-head `book_journals.entity_id` FK check can never ABBA against the head row (6/6 race green). C06 + K03 spawned (c0e9f78c / d707d237). Suite 195/293, clippy+fmt clean. |
| 2026-10-03 | C06 merged_verified (pr-81 + merge ee81785 + wiring 3bd1e72: append-only `settlement_corrections`; credit-apply drives residuals via `allocations::apply` (no journal — note posted at issue); refund/chargeback claw-back reverses inside same uow then money event consumes; per-target `allocations::reverse` + compensating mirror; `payment.correct` = reversal+re-record under one identity; provider reversals claim `payment_source_events` first). Controller: migration 000131 (worker's ALLOCATE placeholder); `pub mod corrections;`; schema_diff +1; finance_settlements shim gained `pub mod settlements` mapping; finance_corrections shim deduped to transitive `settlements_base` mount (clippy::duplicate_mod ×6 — flat `corrections_impl` mount removed); fmt on corrections subtree. Worker terminates post-ledger; C08 ready (deps C06+C07 met). Suite 195/307, clippy+fmt clean. |
| 2026-10-03 | C07 merged_verified: issued-document render + reliable delivery (pr-79 + 9b14254). Content-addressed artifacts from frozen snapshots; dispatch→intent→artifact→leased-job atomic; provider_message_key dedupe on reclaim; dead-letter→WorkItem→requeue(enqueue_seq+1); delivery failure never reverses the invoice; RecordedSink only — no real SMTP, send outside any tx. New `finance::integrations` parent; migration 000129 (worker's 000126 was stale — allocated at integration). Worker terminated; C05 spawned (9f3968a9). Suite 195/280, clippy+fmt clean. |
| 2026-10-02 | C04 merged_verified: AP + bill approval lifecycle (pr-78 + db2746b). Typed commands register→submit→decide→post through uow; approval binds would-be-post digest + beneficiary pin (bank-detail move → APPROVAL_STALE); dup natural-key conflicts park WorkItems; allocation events are the balance truth; migration 000128; 17 proofs. Worker terminated; C07 spawned (0d9947be). Suite 195/269, clippy+fmt clean. |
| 2026-10-02 | C03 review round 4 fixed + pushed (db35ee0): per-target reversal identity (`reverse:{allocation_id}` — multi-allocation voids no longer PK-collide mid-cascade; write-off mirror journal key same treatment); `IssueOutcome.credit_link_created` gates `COMMERCIAL_CREDIT_LINK` effect (zero-gross corrections no longer advertise a missing row). New proof `void_multi_allocation_reverses_all`; zero-gross test now drives `correct_document` and asserts no link row + no effect. Both threads replied + resolved on PR #75. Suite: default 195/0/0, container 252/0/0 (18 receivable proofs), clippy+fmt clean. In flight: C04; queued on SWE-2 cap: C07. |
| 2026-10-02 | C03 review round 3 fixed + pushed (50cec2e): zero-gross credit notes issue clean (materialize no-op + skip `commercial_document_credits` link — CHECK `applied_amount > 0`); document void now coordinates receivables — invoice void reverses standing allocations then VOID_ABSORB closes (`CLOSED|VOIDED`), WRITTEN_OFF/manually-CLOSED fail-closed (`void_requires_unwind`), credit-note void reverses consumed allocations → settlement `REVERSED`; dispute reopen repoints `dispute_work_item_id` to a fresh work item; **real apply-vs-apply deadlock fixed** — settlement insert/re-select moved BEFORE item FOR UPDATE locks (create-path had item→settlement inversion vs existing-path settlement→item; race test caught it); registration.md migration id corrected to 000127. All 4 Devin Review threads replied + resolved on PR #75. Suite: default 195/0/0, container 251/0/0 (17 receivable proofs), clippy+fmt clean. In flight: C04; queued on SWE-2 cap: C07. |
| 2026-10-02 | C03 merged_verified (pr-77 + merge + 3c62fad: AR open-item lifecycle — hook materializes open item/settlement source inside issue tx (FIN-005); allocation-events-are-truth residuals w/ CHECK bounds; typed dispute/promise/write-off/close lifecycle; quote→invoice bounded conversion; reversal = new events). Controller: renumbered migration 000126→000127 (snapshot fix took 000126), wired `pub mod receivables`, `on_document_issued` hook after post-issue artifacts in issue.rs, `From<ReceivableError> for DocumentError`, schema_diff +5 ar_* tables; retired finance_documents' shim include (C02 wired); receivables proofs updated for hook-first materialization (standalone converges created=false). 14/14 AR proofs; container 231/0/0, default 195/0/0, clippy clean. Worker's void-path note (credit voided after consuming allocations leaves them standing) is C05/C06-scope — logged for settlements wave. In flight: C04/C07 pending SWE-2 slots. |
| 2026-10-02 | C02 review round 2 fixed + pushed (83174a2): dimensional journal nets keyed (account, dimension_set_id), inclusive-tax base uses exclusive engine `net`, canonical snapshot bytes persisted to new `commercial_document_snapshots` (tenant 000126 — note: no backfill needed, C02 schema never shipped outside ephemeral test DBs; upgrade-path backfill would recompute the deterministic snapshot + verify digest), period-lock book scope derived from header book_id, cancel_replace requires issue capability, void cancels OPEN schedules. All 6 threads replied+resolved on PR #75; 7th re-review finding (pre-migration snapshot backfill) answered with analysis — vacuous upgrade concern. Suite: default 194/0/0, container 217/0/0, clippy+fmt clean. In flight: C03; queued on SWE-2 cap: C04, C07. |
| 2026-10-02 | K01 merged_verified (pr-74: staged CSV/OFX parsers, source-row dedupe claims, ambiguous rows → WorkItems, bank line commit without posting; tenant 000124 +4 tables). In flight: C02 only. |
| 2026-10-02 | C02 merged_verified (pr-76 + 570702e + e369ece: document kernel — calculator/numbering/immutable issue + corrections; tenant 000125 +9 tables). Controller fixes on integration: per-kind inner capability checks wired (was dead code + real auth gap); all 14 Devin Review findings on PR #75 fixed. In flight: none — C03/K03-unblocked-next wave next. |
| 2026-10-02 | A01 merged_verified (pr-73, +3615: grounding bridge, memory provenance, approval adapter; tenant 000123 widens evidence *_by_kind→VARCHAR(24)). PR #58 merged to main; integration even with main; new umbrella PR opens on next lane merge. |
| 2026-10-02 | K02 merged_verified (pr-72, +3116, pure engine, no migrations). C02 (devin-b7152e37) + K01 (devin-b2c75733) spawned. In flight: A01, C02, K01. |
| 2026-10-02 | A01 spawned (devin-ee969b38). Ready: C02, K01 — queued on SWE-2 cap (external workstreams holding slots). |
| 2026-10-02 | C01 merged_verified via PR #71 + 2d9f9b1 — master data: multi-role parties (+roles/addresses/tax_ids/channels/terms), beneficiary details with revision chain (bank-detail change invalidates pending payment approvals via P10), catalog items/UoM/prices/account-role-mappings, legacy_contact_map (deterministic, no auto-merge — suspects become WorkItems). 12/12 proofs; first post-gate domain lane. Tenant migration 000122. |
| 2026-10-02 | Domain wave started post-gate: C01 spawned (devin-5ae8ff37); K02 spawned (devin-63cade50); A01 queued on SWE-2 cap. fmt chore commit 1d05e62 normalized 66 drifted files (P12 recorded gap) — `cargo fmt --check` green. |
| 2026-10-02 | **P12 GATE ACCEPTED** via PR #70 + 466b5ec — independent reviewer re-ran full §22.3 suite on 0e179d8 (160/0/0 default, 188/0/0 container, clippy clean, docker green), audited every lane's proofs for manufactured green (none), verified local boot + GraphQL/REST auth shape + bootstrap 000114–000121, web lint+vitest 276/276. Finding: fmt drift is 51 files (12 pre-existing + 39 finance/** from merged lanes) — chore fmt commit recommended, not a gate blocker. Foundation frozen-state ends; domain wave unblocks. |
| 2026-10-02 | P12 fanned out (integration-review lane) — independent reviewer session: re-runs §22.3 suite, audits lane evidence, produces gate decision docs. Foundation frozen pending verdict. |
| 2026-10-02 | P11 merged_verified via PR #69 + 5d82482 — expand/backfill/verify/activate operator: per-tenant migration_operations ledger (P03 resume pattern), migration_event_map deterministic id claims (interrupted backfill resumes with zero duplicated postings), migration_parity_reports as §18.1.5 gate evidence, ReplayContext projection-only (no side effects), activation approval-bound + rollback non-destructive. Worker flagged real schema nit: P06 principal_kind VARCHAR(16) < SERVICE_PRINCIPAL(17) — widened additively to VARCHAR(24) inside its migration. 8/8 migration proofs. Tenant migration 000121. Next ready: P12 gate only. |
| 2026-10-02 | P11 fanned out (migration-controller lane) — only ready task after P10; next gate P12 waits on it. Worker cap: 3 free slots. |
| 2026-10-02 | P10 merged_verified via PR #68 + 9fcc3cb — workflow kernel: versioned policy sets (deterministic evaluation + explainable decision log), shared approval engine (digest+scope binding, SoD self-approval deny, expiry, terminal revoke), WorkItem single-owner claim under competition, action preview materialize→execute inside window + stale rejection. 11/11 workflow proofs. Tenant migration 000120; schema_diff fold-in +7 tables. Next ready per verifier: P11 only. |
| 2026-10-02 | P09 merged_verified via PR #67 + a1e6e41 — evidence kernel: deterministic ids from content+scope, append-only provenance edges (SUPERSEDES/cycle-checked), cross-scope references fail closed without leaking existence, write-once payloads + redaction tombstone, keyset pagination, writes inside UoW. Tenant migration 000119. Wave 3 complete (P07/P08/P09).
| 2026-10-02 | P08 merged_verified via PR #66 + 653adfd — jobs substrate: leased jobs (SKIP LOCKED + fencing), outbox staged inside UoW + exactly-once drain, inbox dedupe/digest-conflict, external-effect chain with OUTCOME_UNKNOWN parking, durable dead-letters. Tenant migration 000118 (worker requested 117; P07 took it). Wiring fixes at integration: re-exports that reached through private `use` paths moved to types list, doc-lazy-continuation lint.
| 2026-10-02 | P07 merged_verified via PR #65 + c5a7e39 — posting kernel: book-aware period gate (reject pre-write), UoW-atomic ledger call, 4-lane concurrent posting, FOR SHARE guard blocks period close, legacy-bridge projection parity zero-diff, first-posting currency stamp. Worker found+fixed a real deadlock (pre-locks accounts FOR UPDATE sorted-by-id). Migration 000117.
| 2026-10-02 | P06 merged_verified via PR #64 + c8dcaac — command UoW kernel: envelope→digest→command identity, receipts (UNIQUE op+key, byte-stable replay), effects, audit in one tx; claim consume/withdraw bound to P05; recovery resolves committed truth or None (no fabricated failure). Tenant migration 000116 registered; schema_diff fold-in +3 tables. Wave 3 ready: P07/P08/P09.
| 2026-10-02 | P05 merged_verified via PR #63 + 8477c58 — authorization kernel: claims minted on `entity_memberships` FOR UPDATE linearization (no cross-DB tx), per-channel adapters, global migration 000004. Controller made DDL idempotent (DO-block enum + IF NOT EXISTS) — registering the migration made bootstrap apply it, so module-side DDL double-applied. Canonical SQL at `src/finance/authorization/migrations/catalog.sql`; global head now 000004 / next free 000005. 14/14 authz proofs + 88/0/0 container suite. Next ready per verifier: P06 only.
| 2026-10-02 | P02/P03/P04/R02 fanned out to worker sessions (all on `finance-os/integration`); program PR #58 open (draft). Baseline container suite + clippy still running — P00 evidence appends on completion.
| 2026-10-02 | All four first-wave lanes merged_verified (P02,P03,P04,R02). P05 fanned out — only newly-ready task (P03+P04+P02 merged). Worker cap: 3 free slots until P06/P07/G-family deps land.
| 2026-10-02 | P03 merged_verified via PR #62 — org/entity directory + resumable provisioning. Controller reconciled legal_entity_profile collision with P04 (P04's entity_id-PK table wins; P03 fragment became ALTER migration 000115 adding organization_id+legal_details; 3 code sites moved from singleton to entity_id semantics). Global migration 000003 registered. 152+71 tests green.
| 2026-10-02 | CI caught a real P04 bug post-merge: `canonical_set_digest` deduped on dimension only (`.or_insert`), so same-dimension multi-value sets hashed differently under permutation. Fixed pair-wise dedupe in 8021f48 + persisted proptest regression seed. Ledger note: P04's merged_verified stands (fix landed on the same lane).
| 2026-10-02 | P04 merged_verified via PR #61 — context/value foundation; controller integrated migration m20261002_000114 (tenant_template head → 000115), wired `pub mod finance`, extended schema_diff fold-in (+9 tables). 152 unit + container green.
| 2026-10-02 | P02 merged_verified via PR #60 — real-DB race/replay/fault harness: 18 new proofs (barrier-driven, no sleeps), 127+52 tests green, CI green.
| 2026-10-02 | R02 merged_verified @a9fe36b via PR #59 — OSS docs landed; 7 owner decisions escalated (license, visibility, security contact, DCO/CLA, node-forge, UNLICENSED intent).
| 2026-10-02 | P00/P01 merged_verified on finance-os/integration @7789f21 — baseline suite executed: 122 unit + 39 real-DB tests, 0 failed, 0 skipped (Docker present); clippy clean both manifests; fmt drift (8 files) recorded as pre-existing gap.
| 2026-10-02 | P00/P01 started by controller. Baseline `3e031d4`, no open PRs, clean tree. Missing from supplied pack: `Acceptance_Test_Matrix.md`, `acceptance-tests.json`, `verify_execution_plan.py`, `progress.example.json`, `execution-plan.json` — manifest + validator reconstructed from §25; per-package acceptance criteria in handoff §25 are authoritative until the matrix is supplied. |
| 2026-10-03 | A02 merged_verified (pr-85 merge 06c8d09 + wiring 48c0e06). SME tool lane: 14 declarative contracts (10 reads + 4 previews) — 7 reads (cash_movement, ar_aging, ap_aging, customer_statement, vendor_statement, cash_forecast, receivable/payable views → cited SmeAnswers with snapshot-pinned freshness) + 5 act-mode previews (invoice/bill draft+correct, payment record, receipt apply, bank-match resolve) materializing P10 bound-approval artifacts via workflow::service::create_preview — propose, never execute. Contract gate: unknown→FEATURE_UNAVAILABLE, mode/capability/args→FORBIDDEN; typed Unavailable is a valid answer. Controller wiring: `pub mod sme;`; tool_specs() generates perimeter rows from the contract table (reads→ledger:read/ReadOnly, previews→copilot:write/Mutation so run-loop only offers them in act mode); dispatch→resolve_rest→sme::invoke; serde-free ToolOutcome→result JSON; SmeToolError→17-vocab envelopes (FORBIDDEN→authorization_denied); previews dedup→/status/deduplicated. KNOWN_SCOPES+copilot:write. Suite: worker container 358/0/0 (8/8 finance_agent_sme + 5/5 evals), lib 125/0/0, clippy+fmt clean. 24/51 merged_verified; G02 now ready. Worker 0205c89e terminating. |
| 2026-10-03 | G02 ready — worker spawn queued on org SWE-2 capacity (7-slot cap held by other workstreams; all program workers terminated). Post-G02 wave prompts staged: E01, O01, O02, O03 (critical-path first), O05, X01, X03, X05, R01. |
| 2026-10-03 | G02 merged_verified (pr-86 docs-only + merge 0aa79ad). Independent gate: **ACCEPT**, zero blocking findings, zero journey GAPs. Re-ran full suite: fmt clean, 195/0/0 default, 358/0/0 container (zero skipped), clippy clean both, vitest 276/276, golden parity 2/0/0. Journeys proven to named tests (ar_journey_receipts_dedupe_and_reopen, ap_journey_payment_allocates, prepare_approve_release_sandbox_executes). Independent review: no manufactured green, races barrier-driven, migrations byte-identical. Non-blocking nits recorded: A02 table declares 14 contracts (ledger said 12 — corrected); sme.preview_record_receipt shares proven preview_record handler; stale PG16 comment in tests/common. Post-G02 wave now unblocked: E01, O01, O02, O03 spawning. |
