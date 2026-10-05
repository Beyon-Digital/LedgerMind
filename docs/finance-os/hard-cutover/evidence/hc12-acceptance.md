# HC12 — Independent Final Acceptance Review

- **Reviewer:** independent Devin session `devin-24b77cf128ac40c7ad0659a085c11847` — did not implement any of this work; adversarial re-verification only.
- **Date:** 2026-10-05
- **Reviewed SHA:** `5a4259c7634a51fe46e7cb82cdffe36b32de0e8e` on `finance-os-hard-cutover/integration` (`git rev-parse HEAD`).
  The three commits since `911cb61` (`506d9d3`, `bd837f9`, `5a4259c`) touch only `docs/`, `scripts/`, `.agents/skills/`, and `AGENTS.md` — zero `apps/`/`packages/` change, verified by `git diff --stat 911cb61..5a4259c` (4 files, docs/scripts/skill only). Runtime suites therefore report the identical binary surface on both SHAs; doc findings were re-verified on `5a4259c`.
- **Method:** spec (`REVIEW`/`HANDOFF`/`ACCEPTANCE`/`tasks.json`) read first; every `merged_verified` claim treated as a claim to re-verify, not a fact. All blocking suites re-run on this box against the reviewed checkout; static retirement audit by grep + code read; ~7 evidence claims spot-re-run; negative paths enumerated against test coverage.

## Review run context (applies to every suite below)

- **Artifact identity:** `apps/core` (axum) + `core-worker` binary + `core-container-tests` manifest; `apps/web` Vite SPA; `apps/mobile` Expo; `packages/api-client`.
- **Fixture/DB versions:** testcontainers `postgres:11-alpine` (live containers observed via `docker ps` during the run); global-catalog + tenant-template SeaORM migration heads as of reviewed SHA; Docker 29.7.2; rustc 1.97.1; cargo 1.97.1; node 22.20.0; npm workspaces.
- **Counts basis:** `scripts/run-suite-counted.py` — parses `test result:` lines; `suites` = binaries that produced results; `executed` = passed+failed.
- **Skip policy:** every run used `SKIP_DOCKER_TESTS=0` (explicit do-not-skip). `docker_tests_disabled()` is value-aware: only `1|true|yes|on` disables; `=0` runs; missing Docker under `=0` is fail-closed (`FINANCE-HARNESS-BLOCKED`), not a green skip. Verified in `tests-container/tests/common/mod.rs`.

## 1. Blocking-suite re-runs on the reviewed SHA

| # | Command | Result | Counts |
|---|---|---|---|
| 1 | `cd apps/core && CARGO_INCREMENTAL=0 cargo test` | **PASS** | 11 test binaries, **200 executed / 0 failed / 0 ignored** (log: `/tmp/hc12/cargo-test.log`) |
| 2 | `cd apps/core && SKIP_DOCKER_TESTS=0 python3 ../../scripts/run-suite-counted.py --min-executed 500 --max-ignored 0 --timeout-seconds 5400 -- cargo test --locked --manifest-path tests-container/Cargo.toml` | **PASS** | `suites=72 executed=662 (passed=662 failed=0) ignored=0 rc=0 elapsed=624s` → `FINANCE-GATE-PASS` (log: `/tmp/hc12/container-suite.log`). 72 = 70 test binaries + `unittests src/lib.rs` + `Doc-tests`; matches `ls tests-container/tests/*.rs` = 70 files at this SHA. |
| 3 | `cd apps/core && CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings` | **PASS** | clean, 0 warnings, 1m07s. Only note is a future-incompat warning inside dependency `dsir v0.1.1`, not repo code. |
| 4 | `cd apps/core && CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | **PASS** | clean, 0 warnings, 1m04s |
| 5 | `npm install && npx turbo run lint --filter=@finops/web && npm run build -w @finops/web` | **PASS** | turbo lint 1/1; vite build clean; `apps/web` vitest **69/69**; `apps/web` `tsc --noEmit` clean; api-client build+lint clean, vitest **6/6** |
| 6 | `cd apps/mobile && npx tsc --noEmit && npx jest` | **PASS** | tsc clean; jest **18/18** |

`git status` was clean before and after every run (no partial-tree contamination). tasks.json claims (HC10: 73 suites/663 exec at `230010b`; HC11: 72/662 at `2689066`) reconcile exactly with this run: the −1 suite/−1 test delta is the deleted `contacts_integration` binary, as documented in hc11 evidence.

## 2. Static retirement audit (HC-T23)

Every `retirement-manifest.json` DELETE/REPLACE subject grepped across the full tree at `5a4259c`:

| Subject | Live hits | Detail |
|---|---|---|
| `post_journal_entry` / `apply_journal_entry` (writer fns) | **0** | no definition, no mount, no caller |
| `/api/v1/journal-entries`, `/api/v1/accounts`, `/api/v1/reports/*`, `/api/v1/ledger/*`, `/api/v1/tax/*` mounts | **0** | `lib.rs` route table: only `copilot`, `media`, `preferences`, `workspaces`, `local/*`, `/mcp`, `/graphql`, `/ws/chat` remain on v1 |
| `get_account_balances` / `get_transaction_ledger` / `book_manual_journal_entry` GraphQL fields | **0** | absent from `graphql/` resolvers and frozen `tests/golden/sdl.txt` |
| `projected_ledger_entries` / `tax_postings` writes | **0 runtime** | only DB-level fence triggers (`trg_migration_fence_projected`, `trg_migration_fence_tax`) reference them; `migration_write_retired`/`migration_write_fenced` raise under QUIESCED/RETIRED |
| `chart_of_accounts.current_balance` writes | **0** | master retained for provisioning (`insert_chart_account` inserts; no `current_balance` writers) |
| `book_journals` / `book_journal_lines` / `book_heads` writers | **exactly one path** | `finance/posting/rows.rs` + `finance/migration/postcheck.rs` savepoint-scoped probes only; no second writer exists |
| `legacy_payload` / dual-write arms | **0** | |
| `next`, `urql`, `graphql`, `decimal.js`, `@tanstack/react-table` deps | **0** | absent from `apps/web/package.json` + `package-lock.json`; `app/` `components/` `lib/` trees deleted |
| Selectable-fallback flags / env switches for legacy runtime | **0** | `LaneScope::Legacy` (`accounting/canonical.rs`) is a **read-only probe** on `legal_entity_profile.migration_state='ACTIVE'` for not-yet-migrated tenants — documented "not a fallback"; no env/flag selects a legacy write path |
| `#[allow(dead_code)]` burials | reviewed all 33 sites under `finance/` | all are data-carrier fields on serialized view structs (e.g. `procurement/matching/matcher.rs`, `copilot/enterprise/legacy.rs` `Mapped` — the automations import mapper, invoked only from `service.rs:373`); none bury a writer or a second dispatch path |
| Historical migrations/fixtures deleted | **0 improper deletions** | `apps/core/tests/golden/` + `migrations/*` intact; archived earlier-wave ledgers under `archive/` are non-executable |

**Retirement audit verdict: clean.** `commands::uow` is the sole journal writer; `dispatch.rs` `registered()` whitelists `BOOK_JOURNAL_ENTRY | SECONDARY_BOOK_JOURNAL_ENTRY | RECONCILIATION_OVERRIDE` and rejects unknown command types `unmapped_command_type` *before* dedupe/insert (RM-11 fail-closed).

## 3. Negative paths (enumerated vs. coverage)

| Negative class | Test | Status |
|---|---|---|
| Unauthenticated on v2 command surface | `api_v2_surface.rs` — 401 `UNAUTHENTICATED`, no silent passthrough | covered |
| Unauthenticated on retained v1 REST | `infrastructure_gate.rs` — real 401s | covered |
| Unauthenticated on GraphQL | `infrastructure_gate.rs` — in-envelope error, never HTTP 401 (frozen contract) | covered |
| Cross-tenant entity/book pinning | `api_v2_surface.rs` — cross-tenant pin → 403/404 fail-closed; `finance_isolation.rs` pool+silo | covered |
| Cross-principal / stolen-claim | `finance_workflow.rs`, `authorization/claims.rs` principal+kind check | covered |
| Idempotency-key confusion (same key + changed payload) | `api_v2_surface.rs`, `finance_bank_import.rs`, `finance_close.rs` → `IDEMPOTENCY_CONFLICT` | covered |
| Missing `idempotency_key` | `api_v2_surface.rs` → 400 `INVALID_REQUEST` naming the field | covered |
| Stale/expired/consumed approval reuse | `finance_workflow.rs` — `APPROVAL_STALE`, `claim_already_consumed`, `claim_expired`, staleness marked-and-denied; `stale_preview_rejection_marks_and_denies` | covered |
| Disabled live provider claiming money sent | `finance_provider_payments.rs` + `public_journeys.rs` hc_t08 — `RELEASE_DISABLED` parks without dispatch; `payment_id` null | covered |
| Webhook replay / out-of-order | `finance_provider_payments.rs::webhook_replay_and_out_of_order_never_double_books` | covered |
| Invalid webhook signature | `integrations/payments/webhooks.rs` verifier (sha256-ts-v1 over raw bytes + freshness); exercised through `finance_provider_payments` | covered |
| Unauthenticated `/ws/chat` envelope | code path exists (`realtime/ws.rs` auth-before-session, silent drop) — **no executable test** | **finding F-5 (P2)** |
| MCP surface auth | `POST /mcp` bearer-gated; tool dispatch inherits `copilot::tools::invoke` gate (`finance_copilot_model_tools.rs` proves unadvertised ⇒ uninvocable) | covered at tool-dispatch level |

## 4. Public journeys — mounted router, not library calls

- `public_journeys.rs` (3 tests): every step issues `axum::Router::oneshot` via `common/v2_client.rs` against `v2_router()` + `api_router()` with real `AppState` and real HS256 JWTs + `x-book-id`. Fixture seeding via provisioning services only (permitted by ACCEPTANCE.md); no `service::*` calls inside test bodies. **Genuine wire journeys.**
- `v2_operator_surface.rs` (3 tests): full `open → backup → rehearse → preflight → quiesce → expand → external_scan → verify → approve → activate → postcheck → status → list_operations` chain through mounted `commands/migration.*` routes, plus member-gate FORBIDDEN on each op.
- `cutover_rehearsal.rs` (8 tests): **deviation, inherited and documented** — drives `migration::service::*`/`workflow::service::*` directly (predates the hc10d mounts; machinery cells like kill-injection, lease-denial, DB fence triggers, real `jobs::standard_host` worker are inherently service/DB-boundary). The identical chain is covered at wire level by `v2_operator_surface.rs`. Not a library call dressed as a journey — the file self-documents. See finding F-8.

## 5. Adversarial reads

- **Silent skips:** `grep -rn '#\[ignore' tests-container tests` → **0** in the entire tree. `docker_tests_disabled()` semantics verified above; the counted harness fails on `executed<500` or `ignored>0`. Observed `ignored=0` across all 72 suites.
- **Invented perf percentages:** `hc09-measured-bulk-queries.md` labels latencies as point samples; deterministic parts (statement counts, no per-account query growth) are asserted by `perf_bench`/`perf_posting` invariants — re-ran `perf_bench` green (§6).
- **Unclassified migration rows:** `backfill.rs::classify_journal` maps every malformed shape to `NEEDS_REVIEW` with a reason code (`value_date_missing`, `value_date_invalid`, `no_covering_period`, `account_unresolved`, …); `Disposition::{Mapped,Accounted,Unsupported,NeedsReview}` is exhaustive — no row can escape classification.
- **Duplicate balance authority:** exactly one writer for `book_journals`/`book_journal_lines`/`book_heads` (`finance/posting/rows.rs` + migration savepoint probes); `chart_of_accounts` inserts only via provisioning (`insert_chart_account`) and `finance::accounts::service` — no balance-column writers. Single authority confirmed.
- **Unsupported-provider truthfulness:** settlements release parks at `RELEASE_DISABLED` (never a provider call, follow-up WorkItem); `finance_agent_enterprise.rs` `x05_*` tests assert capability gradation sandbox-vs-production and out-of-range compat blocks activation.

## 6. Spot-check log (claimed evidence re-run by this reviewer)

| Claim (source) | Re-run command | Claimed | Observed | Verdict |
|---|---|---|---|---|
| HC10 `integrated_public_journeys` (tasks.json) | `cargo test --test public_journeys` | journeys green on mounted router | **3 passed / 0 failed** in 9.35s | confirmed |
| HC10-D operator mounts (hc10 evidence) | `cargo test --test v2_operator_surface` | full chain via routes | **3 passed / 0 failed** in 8.29s | confirmed |
| HC05 worker process (tasks.json `worker_*`) | `cargo test --test worker_host` | spawn/heartbeat/lease/drain/fairness | **7 passed / 0 failed** in 4.26s | confirmed |
| HC06 v2 contract negatives | `cargo test --test api_v2_surface` | 401/403/404/409/idempotency | **3 passed / 0 failed** in 11.04s | confirmed |
| HC09 perf invariants (hc09 evidence) | `cargo test --test perf_bench` | statement-count invariants | **1 passed / 0 failed** in 3.19s | confirmed |
| HC01 fail-closed infra gate | `cargo test --test infrastructure_gate` | bootstrap + auth + CORS contract | **4 passed / 0 failed** in 2.95s | confirmed |
| HC11 `tests_preserved` suite totals | full counted run (§1.2) | 72 suites / 662 exec / 0 failed | **exactly 72 / 662 / 0 / 0** | confirmed |
| HC11 client build claims | `turbo lint`, `vite build`, vitest web/api-client, `tsc`+jest mobile | all green | lint+build PASS; vitest 69/69, 6/6; tsc clean; jest 18/18 | confirmed |

## 7. Acceptance matrix — every ID on this SHA

| ID | Verdict | Evidence (all counts from this reviewer's runs on the reviewed tree) |
|---|---|---|
| HC-T01 | **PASS** | `finance_authorization.rs` (scope/permission denials before effects), `api_v2_surface.rs` member-gate FORBIDDEN, `uow.rs` `unmapped_operation` reject pre-dedupe; invoice flow posts constrained journal without manual-post authority (`public_journeys` hc_t07). |
| HC-T02 | **PASS** | `finance_workflow.rs`: missing/expired/consumed/cross-principal/cross-book/wrong-payload approvals all fail closed (`claim_already_consumed`, `claim_expired`, `APPROVAL_STALE`, stolen-claim principal check); membership-revocation race + valid same-command recovery retained. |
| HC-T03 | **PASS** | `finance_books.rs`/`finance_multi_book.rs`: same-currency SECONDARY rejects generic posting, explicit secondary path binds treatment map, primary balances unchanged; multi-book batch rollback; concurrent `one_active_primary` rejection observed green in run. |
| HC-T04 | **PASS** | §2 audit: single canonical writer; zero live legacy callers/routes/tools; retired requests hit dispatch rejection, not fallback; dependency boundary enforced (only `posting/rows.rs` + migration probes write). |
| HC-T05 | **PASS** | `finance_migration.rs`: seeded-legacy parity, deterministic ids, re-issue noop, retained event ids/fingerprints; mid-batch restart + double-rerun dedupe in `cutover_rehearsal.rs`; historical decoders reachable only via migration path. |
| HC-T06 | **PASS** | `finance_periods.rs`: closed/locked/missing periods reject before effects in both lock orderings; `functional_currency_immutable_after_first_posting`, `concurrent_period_overlap_rejected`, `period_state_machine_and_guard` all green. |
| HC-T07 | **PASS** | `public_journeys.rs::hc_t07_*` — invoice→issue→frozen snapshot→partial receipt→allocate→excess→bank import→reconcile→aging/tie-out→reverse→retry, all through the mounted router; re-run 3/3. |
| HC-T08 | **PASS** | `public_journeys.rs::hc_t08_*` — bill→approve→stale-approval invalidation→sandbox payment→allocate→reconcile→correction→AP/GL tie-out; disabled live provider parks `RELEASE_DISABLED` with no money claim; concurrent allocation race asserted. |
| HC-T09 | **PASS** | `api_v2_surface.rs` replay-verbatim + `IDEMPOTENCY_CONFLICT`; `cutover_rehearsal.rs` uncertain-commit recovery via stable command/receipt identity; outcomes endpoint returns `found:false`/receipt without re-dispatch. |
| HC-T10 | **PASS** | `finance_posting.rs`, `finance_tax.rs`, `finance_match_math.rs`, `finance_document_math.rs`, `finance_properties.rs` proptests; `render::format_money` 4-dp invariant; zero weakened expectations found in the deleted-surface diff (assertions ported, not regenerated). |
| HC-T11 | **PASS** | `finance_isolation.rs`, `api_v2_surface.rs` cross-tenant pins 403/404, silo-plane rehearsal (`silo_plane_full_upgrade_rehearsal`), pool `search_path` identifier gate (`db::routing::assert_safe_schema_name`), group reporting via explicit per-source authority. |
| HC-T12 | **PASS** | `finance_copilot_model_tools.rs`: `sme.*` advertised for capable principal on canonical tenant only (`tools_for` per mode); absent+uninvocable on legacy tenant/auditor/naked ctx; `copilot_evals.rs` drives real `RunnerEngine` + scripted `TestCompletionModel` — tool results reach the next model turn; resume after interruption covered. |
| HC-T13 | **PASS** | `finance_copilot_act_gate.rs` + `finance_agent_sme_evals.rs`: preview never executes, preview bound to live version, readonly ctx denied preview tools, injection (`sme.erase_ledger`) rejected; MCP/schedules share the same UoW/policy/receipt path (`mcp::dispatch → tools::invoke`). |
| HC-T14 | **PASS** | `worker_host.rs` 7/7 re-run: real spawn/heartbeat/lease-reclaim/drain/fairness; `core_worker.rs` binary (`--once`, `--check-readiness`, FOR UPDATE SKIP LOCKED + fencing); Dockerfile builds+ships it; compose `worker` service; local embedded `standard_host`; `hc10-local-plane.log` real-process rehearsal. See F-6 for the stale rolling binary note. |
| HC-T15 | **PASS** | `finance_provider_payments.rs` (1929 lines): sandbox dispatch, `payment.submitted`/`payment.settled` webhooks to SETTLED, replay/out-of-order never double-books, `sha256-ts-v1` signature + freshness verification, `PROCESSED` dedupe rows; quiesce quarantine via DB fence triggers. |
| HC-T16 | **PASS** | `infrastructure_gate.rs` verbatim preflight contract: `last-event-id`, `idempotency-key`, `x-book-id` allowed; GET/POST/PUT/PATCH/DELETE/OPTIONS allowed; forbidden origins denied; v2 surface preflight identical. SSE resume: durable `after_sequence` replay (`copilot_runs.rs:339`) + client `last-event-id` reconnect tests (`copilot-events.test.ts`, 69/69 vitest). |
| HC-T17 | **PASS** | All shipped clients built/typechecked/tested (§1.5–1.6): web lint+build+69 vitest, api-client 6/6, mobile tsc+18 jest, desktop uses `local/session` + v2 surface. Zero `next`/`urql`/`graphql` imports or deps. Limitation: physical-device/EAS and Tauri-webview smoke not executed on this VM — declared not-run, not claimed. |
| HC-T18 | **PASS** | `infrastructure_gate` provision→ACTIVE no manual SQL; `finance_migration.rs` pooled full chain; `silo_plane_full_upgrade_rehearsal`; `unmigrated_and_unsupported_storage_refused_safely` typed refusals; `schema_diff.rs` golden-bound; ported `local-plane-rehearsal.sh` now drives v2 ops. |
| HC-T19 | **PASS** | `cutover_rehearsal.rs` 8 tests: kill at claim/heartbeat/submission/finalize, resume without duplicate rows/effects, lease-denial, zero-drain, evidence-anchor, restore probes; missing-source → NEEDS_REVIEW (§5). |
| HC-T20 | **PASS** | `finance_migration.rs` stale-epoch/ordering tests; approval-bound `migration.approve`; single-activation semantics; DB-level fence independent of process flags. |
| HC-T21 | **PASS** | `migration_write_fence` triggers on `events`, `projected_ledger_entries`, `tax_postings`, `chart_of_accounts`, `book_heads`, `book_journals`, `book_journal_lines` — RETIRED-mode denial is DB-enforced, so an old binary that ignores flags still cannot write; QUIESCED fences all non-bypass writes. `worker_host` expired-lease reclaim + fencing verified live. |
| HC-T22 | **PASS** | `migration.rollback`/`resume` mounted+rehearsed; forward-recovery + receipt reconciliation in `finance_settlements.rs` (dedupe replay writes nothing); automated rollback cannot resurrect a writer — the fence is DDL, not process state. |
| HC-T23 | **PASS** | §2 audit clean; tests preserved (72/662 vs claimed 72/662); deletion ledgers (`hc11-backend-deletion.md`, `hc11-frontend-deletion.md`) consistent with the tree. |
| HC-T24 | **PASS** | `rust-release.yml`: `container-tests` job runs the counted suite (min-executed 500/max-ignored 0/5400s), `publish` `needs: [build, container-tests]`; `SKIP_DOCKER_TESTS` presence check; no `continue-on-error` on required tests; my own `SKIP_DOCKER_TESTS=0` run is the proof. |
| HC-T25 | **PASS** | `perf_bench`/`perf_posting` statement-count + depth invariants green in my run; hc09 evidence honest (deterministic counts + labeled point samples, no fabricated percentages). |
| HC-T26 | **PASS** | `hc10-domain-coverage.md` maps 34 domains to public paths or explicit unsupported status; prior independent review spot-checked mounts; this run's 72-suite sweep executes every domain file — no accepted feature is library-only. |
| HC-T27 | **PASS-WITH-FINDINGS** | 10/10 LM-PAR findings have closure evidence (see §8). Docs describe the final architecture at `5a4259c` — but residual drift remains (F-1..F-4, F-7). No dedicated release-notes file exists disclosing the breaking API change — closest coverage is `docs/deployment/*.md` + hc11 deletion docs + `versioning-and-upgrade.md` (proposal). Treated as finding, not blocker: the breaking-change disclosure exists but is scattered, not consolidated. |

## 8. LM-PAR finding dispositions

| Finding | Disposition on this SHA |
|---|---|
| LM-PAR-01 legacy writer bypass | **CLOSED** — writers deleted; single canonical writer; DB fence triggers deny retired tables |
| LM-PAR-02 posting authority | **CLOSED** — `commands/authority.rs` 324 mapped ops; `journal.post` requires `journal:post` capability + mandatory claim + approval binding; unmapped rejected |
| LM-PAR-03 secondary-book contamination | **CLOSED** — explicit SECONDARY dispatch type; same-currency rejection tested |
| LM-PAR-04 unmounted v2 APIs | **CLOSED** — `domains::router()` merges into `v2_router()`; mounted-route tests prove reachability |
| LM-PAR-05 hidden sme tools | **CLOSED** — `tools_for` capability gate; unadvertised ⇒ uninvocable; advertised only on canonical tenants |
| LM-PAR-06 no worker host | **CLOSED** — `core-worker` binary + `WorkerHost` + compose/Dockerfile/CI artifact |
| LM-PAR-07 CORS conflict | **CLOSED** — explicit origin list + verbatim preflight contract test |
| LM-PAR-08 CI omits DB suite | **CLOSED** — counted container suite is a `publish` blocker |
| LM-PAR-09 per-account query growth | **CLOSED** — keyset indexes + statement-count invariants green |
| LM-PAR-10 ledger drift | **CLOSED-WITH-RESIDUAL** — canonical docs coherent; residual drift items listed as F-1..F-4 below |

## 9. Findings

**P1 (blocking): none found.** Every blocking suite is green on the reviewed tree; static audit found no live legacy remnant, no second writer, no fallback flag, no silent skip, no unclassified-row path, no unsupported-provider success claim.

**P2 (non-blocking, needs owner decision):**

- **F-1** `docs/finance-os/hard-cutover/coverage.json` `acceptance_map` uses a **stale HC-T numbering** that does not match `ACCEPTANCE.md` semantics (its `HC-T01` = "baseline suites execute" vs. spec's "operation permission mandatory"; the map is a stage-era artifact). `tasks.json` `acceptance_ids` use the correct spec semantics. Risk: a reader cross-referencing coverage.json mis-maps acceptance IDs. Fix: regenerate or annotate the map as stage-scoped.
- **F-2** `AGENTS.md` "apps/core specifics" still claims the container suite "skips cleanly without Docker (a bare green run may have silently skipped DB-backed proofs)" — stale since HC01's fail-closed gate + counted harness (`SKIP_DOCKER_TESTS=0` is do-not-skip; missing Docker is a failure). The `5a4259c` de-stale pass fixed the API claims but missed this line.
- **F-3** `docs/deployment/packages.md` is stale in two places: (a) `core-worker` annotated "not in the Dockerfile or compose today" — it is in both (Dockerfile lines ~15–24, compose `worker` service) since `a49bd42`; (b) §"Migration operations" claims §7 operator ops "have no HTTP route" — all 15 `migration.*` ops are mounted (`domains/migration.rs` + `ops.rs`), proven live by `v2_operator_surface` 3/3.
- **F-4** `docs/deployment/local-desktop.md` repeats the same stale "§7 operator ops are library-only" claim.
- **F-5** `/ws/chat` unauthenticated negative path has **no executable test**: bad-token envelopes are silent-dropped by design (`realtime/ws.rs` comment), golden WS fixtures cover only malformed/unknown-scope envelopes, so no test asserts refusal. The auth gate exists in code; only the test is missing.
- **F-6** `apps/core/bin/linux-amd64/` ships only `core` — the committed rolling artifact (`d0452d8`, Oct 4) predates `a49bd42` (Oct 5). The release workflow already builds+publishes `core-worker`; it will land on the next publish run. Not a runtime defect.
- **F-7** Consolidated breaking-change **release notes do not exist as a single artifact**. The facts are documented (hc11 deletion ledgers, deployment docs, ADR-0010, README "breaking financial API change" context) but there is no operator-facing release note enumerating: removed `/api/v1` financial routes + GraphQL finance fields, upgrade path, minimum compatible client set, and remaining explicitly-unsupported features (recon-override form, CSV export — flagged in hc11b as "feature-absent" gaps needing a scope decision). HC-T27's release-documentation clause is met in substance, scattered in form.
- **F-8** `cutover_rehearsal.rs` drives `migration::service::*`/`workflow::service::*` directly rather than the mounted router (documented deviation from the HC10 review; wire-level coverage of the same chain exists in `v2_operator_surface.rs`). Recommendation carried forward: re-point `open_to_expanded` at `cmd()` now that mounts exist.

**P3 (observations only):**

- `docs/prd.md` describes the pre-cutover architecture (FastAPI gateway, GraphQL perimeter, projected read tables); its banner explicitly frames it as "the original design record," mitigated but present.
- `docs/finance-os/oss/versioning-and-upgrade.md` (labeled **proposal**) still describes `/api/v1` + GraphQL as active compatibility promises — stale in a document that is itself not yet operative.
- `inventory.json` is a point-in-time snapshot at `829c832` (pre-HC11) with explicit maturity vocabulary — accurate *for its SHA*; do not read it as current state.

## 10. Final verdict

**ACCEPT-WITH-FINDINGS.**

All 27 acceptance IDs verified PASS on `5a4259c` against the reviewer's own suite re-runs (HC-T27 carries the doc-drift findings). All 10 LM-PAR findings have closure evidence in-tree. Zero unresolved P1s, zero silent skips (`ignored=0` across 72 suites + 0 `#[ignore]` in the tree), zero unclassified migration rows, exactly one balance authority per table, no hidden old writer, no unsupported-provider success claim. The eight P2/P3 findings are documentation/ledger drift and one untested negative path — none change runtime behavior; all are safe to fix forward on the integration branch.

Signed: independent reviewer `devin-24b77cf128ac40c7ad0659a085c11847`, 2026-10-05.
