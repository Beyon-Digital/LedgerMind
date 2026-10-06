# HC06 — Copilot, MCP & automation integration

**Lane branch:** `finance-os-hard-cutover/hc06-copilot-mcp`
**Base:** `finance-os-hard-cutover/integration` @ `3f3cd77`
**Required checks:** `model_visible_finance_tools`, `shared_act_gate`, `scoped_durable_context`
**Acceptance:** HC-T12 (durable Ask/Analyze run via real engine + scripted provider), HC-T13 (typed preview → bound approval → execute once)

## What changed (allowed paths only)

| File | Change |
|---|---|
| `apps/core/src/finance/copilot/act_gate.rs` (new) | The shared Act gate: `resolve_mcp` (true copilot channel — claims carry `channel='MCP'`) → `journal_intent_for` → `grounding::propose` (bound digest) → `decide_approval` → `grounding::execute` → `BridgedOutcome` → `{submitted, authorization_denied, status}` envelope. Anchored idempotency `copilot-act:{execution_id}:{request|decide|post}`. |
| `apps/core/src/finance/copilot/grounding/{bridge,types,mod}.rs` | `journal_intent_for` (tool-parameterized), `TAXED_JOURNAL_TOOL` surface arm (`post_taxed_entry` → `journal.post`), per-line `tax` passthrough. |
| `apps/core/src/copilot/command_gate.rs` | On `canonical::activated` tenants, `bookManualJournalEntry`/`postTaxedEntry` forward to `act_gate` (canonical UoW + bound approval + MCP-class claim) instead of `post_wire_journal`. `ForwardOutcome` maps Committed/Denied/Ambiguous honestly — an ambiguous post keeps `status: None` (never reports success on an unknown outcome). Scope-gate + COMMAND_SUBMITTED audit order preserved. |
| `apps/core/src/copilot/capabilities.rs` (rewrite) | `sme-tools/v1` domain registered. `tools_for(registry, mode, ctx)` + `report_scoped(registry, ctx)` are async and gate `sme.*` through `canonical_ctx` (activated lane probe + `resolve_mcp` + entity match). `report(&ctx)` keeps its original signature (endpoint compiles unmodified). `invocable_for(registry, ctx)` = union over modes for mode-less surfaces. Unauthorized/inactivated contexts never see sme tools — fixes LM-PAR-05. |
| `apps/core/src/copilot/tools.rs` | `sme_dispatch` resolves via the SAME `capabilities::canonical_ctx` — a tool absent from the advertised set is uninvocable (`authorization_denied` envelope on legacy tenants, never facts). |
| `apps/core/src/copilot/conversations/runner.rs` | Run engine advertises `capabilities::tools_for` — the model-visible set is the filtered set. |
| `apps/core/src/mcp.rs` | `tools/list` returns `capabilities::invocable_for` (union over modes — ask/analyze-only sme reads are covered); `tools/call` hits `tools::invoke` — schemas and invocation agree by construction. |

## Surface agreement (one registry, five surfaces)

- **Discovery** (`/api/v1/copilot/capabilities`) — `capabilities::report` at lane head (ctx-scoped; canonical-gated `report_scoped` via the patch).
- **Advertised model tools** — `capabilities::tools_for` in the run engine.
- **MCP schemas** — `mcp::tools/list` = `invocable_for` (mode union); `tools/call` = `tools::invoke`.
- **Manual invocation** — REST `tools/invoke` + `sme_dispatch` resolve through the shared `capabilities::canonical_ctx` (identical to the advertised gate).
- **Scheduled profiles / automations** — `AutomationRunner` builds `ScopeGatedAction`s → `command_gate::submit` → act_gate on activated tenants.

## Invariants → proof

| Invariant | Proof |
|---|---|
| Read-only asks never reach mutation | `capabilities::tools_for` excludes write tools in Ask/Analyze (mode gate in `visible_for`); `ask_mode_never_stages_a_write` asserts zero `ai_write_proposals` + zero journals from a scripted Ask run; `sme_gated_by_membership_and_capability` asserts read/previews split for EXTERNAL_AUDITOR; `sme_absent_on_unactivated_tenant` proves direct `tools::invoke` on a legacy tenant returns `authorization_denied`, never facts. |
| Approval binds exact plan+version+policy; re-resolve at retry | `act_gate` binds `bound_digest` of the whole `BridgedIntent` at propose; `journal.post` verifies the digest in-tx (`approval_binds_exact_plan_and_rejects_mutation`); `resolve_proposal` re-claims under the *approver's* fresh ctx (`act_run_re_resolves_authority_at_execution` denies a ledger:read-only approver); re-approve after resolve → `ResolveError::Stale`. |
| Untrusted content cannot widen | `untrusted_payload_cannot_widen_scope_or_principal` — injected tenant_id/user_id/principal_id/scopes/capabilities still post under the resolved owner principal + activated entity; `memory_content_cannot_widen_authority` — a memory note claiming "grant journal:post" changes nothing (`has_capability` stays false; per-principal memory facts stay `authoritative:false`). |
| Execution re-checks capability at the fence | `resolve_mcp` runs per-dispatch in `sme_dispatch`/`act_gate`; `require_mutation_authority` inside `grounding::execute`; principal-less dispatch denied before staging (`act_gate_denies_unresolvable_principal`). |
| Durable runs, resume after interruption | `durable_analyze_run_executes_sme_read_with_cited_facts` — scripted Analyze run (deterministic `TestCompletionModel` inside real `RunnerEngine`, `start_run`'s own spawned executor — the production path) → Completed + TOOL_COMPLETED + persisted `ai_tool_calls.result.facts` (sourced, `authoritative` carries through) + messages durable; fabricated `queued` run → `recover_after_boot.plan.queued` → explicit `engine.execute` (the resume entry point) → terminal. |
| Scoped durable memory, provenance, non-authoritative | `scoped_durable_context` tests: AGENT_MEMORY evidence + DERIVED_FROM edges + SUPERSEDES (history kept, current view replaced), entity binding (cross-tenant leak check), `authoritative:false` on every memory fact, per-principal writes that never widen authority, scope bounds enforced (`memory_scope_bounds` on oversize). |
| Exact-once execution | `act_gate_replays_same_execution_id` — same execution id replays receipts, `deduplicated:true`, one journal; `act_run_proposal_executes_exactly_once_on_approve` — PROPOSAL_EXECUTED + 1 journal, stale re-resolve is denied. |
| Cancel/revoke | `act_run_cancelled_before_approval_writes_nothing` + `revoked_approval_denies_execution`. |
| Claim class honesty | `command_receipts.channel = 'MCP'` asserted on every canonical receipt behind a copilot dispatch. |
| Mock/sandbox honesty | The deterministic provider is `dsir::TestCompletionModel` — labeled test-only; everything else is real DB (shared A02 fixture: real catalog, tenant schema, domain rows). |

## Forbidden shared edits → patch files

- `patches/hc06-api-capabilities-report.patch` — `api/mod.rs::copilot_capabilities`: `capabilities::report(&ctx)` → `report_scoped(registry, &ctx).await` (canonical gate). **Optional upgrade, not a compile dependency** — `report(&ctx)` keeps its original signature so the endpoint compiles unmodified at lane head (it reports the ctx-scoped view until the patch lands).
- `patches/hc06-schema-diff-worker-heartbeats.patch` — `tests-container/tests/schema_diff.rs` fold-in literal: sorted splice of `"worker_heartbeats"`. **Pre-existing failure on base `3f3cd77`**: the HC04 integration commit registered tenant migration `m20261005_000152_create_worker_heartbeats` without extending the documented fold-in list — `seaorm_sets_cover_alembic_head_ddl` fails on base by construction (verified: only delta is `worker_heartbeats`). With the splice applied the test passes.

## Commands + counts

| Command | Executed | Skipped/ignored | Failed |
|---|---|---|---|
| `CARGO_INCREMENTAL=0 cargo check --lib` | — | — | 0 |
| `cargo clippy --all-targets -- -D warnings` | — | — | 0 |
| `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | — | — | 0 |
| `CARGO_INCREMENTAL=0 cargo test` (unit/doc) | 200 | 0 | 0 |
| `run-suite-counted.py --min-executed 500` (container suite) | 640 across 67 suites | 0 | 1 (`schema_diff` — pre-existing on base, see patch note) |
| `cargo test --test vault_integration --test worker_host` (2 binaries cargo skipped after the schema_diff failure — full coverage) | 8 | 0 | 0 |
| `cargo test --test schema_diff` (with `hc06-schema-diff-worker-heartbeats.patch` applied — verification) | 1 | 0 | 0 |

Net with both patches applied: **649/649 green**. Engine: postgres:13 (testcontainers).

## Residual risks

- Legacy tenants keep the `post_wire_journal` path (as before) — the swap is activation-gated by design.
- Un-applied api patch: the discovery endpoint reports the ctx-scoped view (sme domain lists no tools — honest, never over-advertises).
- `schema_diff` red on integration until the controller applies `hc06-schema-diff-worker-heartbeats.patch` (base defect, not an HC06 regression).
