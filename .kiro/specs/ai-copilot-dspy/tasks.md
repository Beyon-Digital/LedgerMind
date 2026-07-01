# Implementation Plan: AI Copilot (DSPy)

## Overview

This plan builds the DSPy-based **AI Copilot** subsystem as a new `finops_api/copilot/` package **inside the existing `apps/api`** (FastAPI / `uv`) service, bottom-up, following the design's module layout. The sequence is: (1) add the `dspy` dependency and package scaffolding, (2) `errors.py` + the env-driven `LM_Backend` config (`lm_config.py`) with a deterministic `Mock_LM`, (3) the typed `signatures.py` and the prebuilt + custom `modules.py`, (4) the logical `tables.py` definitions added to spec-1's `tenant_metadata`, (5) the `grounding.py` resolver-sourced read path, (6) the tenant-scoped `store.py`, (7) the `command_gate.py` single mutation gate, (8) the `engine.py` capability orchestrators (suggestions, reconciliation, chat), (9) automation definition persistence + the async `automation.py` runner, (10) the `eval_harness.py`, and finally (11) wiring the copilot GraphQL/HTTP operations into the existing Strawberry schema so nothing is orphaned.

The implementation language is **Python** (the design specifies it), managed by `uv`. This spec **reuses unchanged** the spec-1 `Connection_Resolver`/`TenantContext`, the spec-3 `RBAC_Scope_Guard`, the `Authorized_Command_Path` (`bookManualJournalEntry` → `ledger_client.commit_transaction`; `overrideAiReconciliation`), and the `Auth_Guard`. It **adds no migration**: the AI tables are a logical/assumed dependency owned by the spec-1 `Tenant_Schema_Template`, and DB-backed tests apply them through that template in ephemeral-PostgreSQL fixtures.

Money is handled exclusively as exact `Decimal` / `Monetary_String` over `NUMERIC(28,4)` — never binary float. The copilot is advisory-only: every ledger effect flows through the single `Command_Gate`. Testing follows the design's strategy: fast in-process property tests (Hypothesis, min 100 iterations) with a deterministic `Mock_LM` for pure logic, DB-backed property tests against an ephemeral PostgreSQL (Testcontainers or a CI service container) for persistence/routing behavior, plus EXAMPLE/EDGE_CASE/SMOKE/INTEGRATION coverage. Each of the 15 correctness properties maps to a single property-based test placed close to the implementation it validates.

## Tasks

- [x] 1. Add the DSPy toolchain to `apps/api`
  - [x] 1.1 Add the `dspy` dependency and create the `copilot` package
    - Add `dspy-ai>=2.5` to `apps/api/pyproject.toml` project deps (referenced only via its LM abstraction); `hypothesis`, `sqlalchemy[asyncio]`, `asyncpg`, `grpcio`, `fastapi`, `strawberry-graphql`, `testcontainers[postgresql]` are already present from prior specs
    - Create the `src/finops_api/copilot/` package with an empty `__init__.py`; sync the `uv` lockfile
    - _Requirements: 1.2_

  - [x] 1.2 Write SMOKE test for the DSPy import and Mock_LM binding
    - **SMOKE**: `dspy` imports cleanly in the `apps/api` environment and a `Mock_LM` binding loads without contacting any external endpoint (1.4); confirm the `copilot` package contains no Alembic/migration module — AI-table creation is owned by the spec-1 `Tenant_Schema_Template` (13.1, 13.4)
    - _Requirements: 1.4, 13.1, 13.4_

- [x] 2. Implement copilot errors and the configurable LM backend
  - [x] 2.1 Create `copilot/errors.py`
    - Define `CopilotConfigError`, `GroundingUnavailableError`, `AuditUnavailableError`, and `AuthorizationDeniedError`; `CopilotConfigError` carries the offending environment variable name in its message
    - _Requirements: 1.5, 3.6, 11.5_

  - [x] 2.2 Implement `copilot/lm_config.py` (`LMSettings`, `load_lm_settings`, `configure_lm`, `build_mock_lm`)
    - Implement frozen `LMSettings(provider, params)` whose `__repr__` excludes every `params` value (credentials never logged); `load_lm_settings()` reads `COPILOT_LM_PROVIDER` and, for `azure_openai`, the `AZURE_OPENAI_*` variables verbatim from the environment with no credential literal in source, raising `CopilotConfigError` naming the first missing/empty required variable before any LM request is issued
    - Implement `configure_lm(settings)` binding `dspy.LM` to Azure OpenAI via the DSPy abstraction for `azure_openai`, and `build_mock_lm(scripted)` returning a deterministic network-free `Mock_LM` bound via `dspy.configure(lm=...)` for `mock`; modules reference the LM only through `dspy.settings.lm`
    - _Requirements: 1.2, 1.3, 1.4, 1.5, 1.6, 12.1_

  - [x] 2.3 Write property test for environment-sourced, fail-fast LM configuration
    - **# Feature: ai-copilot-dspy, Property 1: Configuration is environment-sourced and fail-fast** — fast (no DB, no network); for random env maps over the required variables, `load_lm_settings()` returns an `LMSettings` whose fields equal exactly those values with no source literal; and for any single required variable removed/emptied it raises `CopilotConfigError` naming that exact variable and issues no LM request (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 1.2, 1.5**

  - [x] 2.4 Write EXAMPLE test for provider binding and swappability
    - **EXAMPLE**: the `azure_openai` path binds an Azure-bound `dspy.LM` through the abstraction with transport mocked (1.3); swapping the binding from `mock` to `azure_openai` requires no change to any signature/module/capability definition (1.6)
    - _Requirements: 1.3, 1.6_

- [x] 3. Implement DSPy signatures and composable modules
  - [x] 3.1 Implement `copilot/signatures.py`
    - Declare typed `dspy.Signature` classes (`CategorizeTransaction`, `ScoreMatch`, `AnswerWithGrounding`, plus automation step signatures) with every input/output field; mark untrusted fields (`transaction_text`, `bank_transaction`, `user_message`) as declared **data** `InputField`s and never concatenate untrusted text into a docstring/instruction; keep monetary values out of model-generated numeric outputs (amounts sourced from grounding/request as `Monetary_String`)
    - _Requirements: 1.1, 2.4, 10.1, 14.1_

  - [x] 3.2 Implement `copilot/modules.py` (prebuilt + custom modules)
    - Implement custom `dspy.Module` subclasses `SuggestionModule` (wrapping `dspy.ChainOfThought`), `ReconciliationModule` (wrapping `dspy.Predict`), and `ChatModule` (wrapping `dspy.ReAct` with read-only grounding tools); each `forward` produces every declared output field from the declared input fields and is invocable in isolation under a `Mock_LM`
    - _Requirements: 2.1, 2.2, 2.3, 2.4, 15.3_

  - [x] 3.3 Write property test for module signature conformance and composition
    - **# Feature: ai-copilot-dspy, Property 3: Module signature conformance and composition** — fast (Mock_LM); for any prebuilt or custom-composed module invoked with values for every declared input field, the invocation returns an output object carrying every declared output field, including for custom modules that internally compose child modules (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 2.3, 2.4**

  - [x] 3.4 Write property test for deterministic capability execution under a Mock_LM
    - **# Feature: ai-copilot-dspy, Property 2: Capabilities complete deterministically under a Mock_LM with no external call** — fast (Mock_LM, network-disabled); for any capability module executed with a fixed grounding string and fixed request input, the call completes without contacting any external endpoint and two executions with identical inputs produce identical advisory outputs (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 1.4, 2.5, 15.1, 15.2**

  - [x] 3.5 Write EXAMPLE test for capability composition
    - **EXAMPLE**: each capability exposes modules with declared signatures (1.1); prebuilt `Predict`/`ChainOfThought`/`ReAct` are constructible (2.1); a custom `dspy.Module` subclass composes children (2.2); a single module is invocable in isolation under a `Mock_LM` (15.3)
    - _Requirements: 1.1, 2.1, 2.2, 15.3_

- [x] 4. Define the logical AI table set
  - [x] 4.1 Implement `copilot/tables.py`
    - Add the `AI_Table_Set` as SQLAlchemy Core tables attached to spec-1's `tenant_metadata` (`MetaData` with schema bound at apply time): `ai_suggestions`, `ai_reconciliation_proposals`, `ai_chat_sessions`, `ai_chat_turns`, `ai_automation_definitions`, `ai_automation_runs`, `ai_action_audit`, mirroring the design's columns/constraints (`UNIQUE(session_id, turn_index)`; JSONB `trigger`/`steps`/`action`; append-only `ai_action_audit`); every monetary column (`proposed_amount`) is `Numeric(28, 4, asdecimal=True)`; author NO migration here
    - _Requirements: 13.1, 13.2, 13.3, 13.4_

  - [x] 4.2 Write EXAMPLE structural assertions for the AI table money columns
    - **EXAMPLE**: after applying the spec-1 `tenant_template` (which owns these tables) into a test schema, introspect the catalog to assert each AI monetary column is `NUMERIC(28,4)` (13.3) and that this package contributes no migration of its own (13.1, 13.4)
    - _Requirements: 13.1, 13.3, 13.4_

- [x] 5. Checkpoint - config, errors, signatures, modules, and table definitions
  - Ensure all tests pass, ask the user if questions arise.

- [x] 6. Implement the Grounding_Builder
  - [x] 6.1 Implement `copilot/grounding.py` (`GroundingContext`, `build_grounding`)
    - Implement `build_grounding(registry, catalog, ctx, *, options)` that reads `chart_of_accounts`, `projected_ledger_entries`, and `events` **only** through `resolve_connection(registry, catalog, ctx)`, includes only rows resident in the acting tenant's schema, carries monetary values as `Decimal`/`Monetary_String` with four fractional digits (never `float`), exposes a deterministic `render()` for a DSPy input field, and raises `GroundingUnavailableError` if the resolver fails (yielding no context)
    - _Requirements: 3.1, 3.2, 3.4, 3.6, 14.3_

  - [x] 6.2 Write EDGE_CASE test for grounding fail-closed on resolver failure
    - **EDGE_CASE**: when `resolve_connection` raises `TenantResolutionError`/`SiloRoutingError` for the acting context, `build_grounding` raises `GroundingUnavailableError` and returns no grounding (3.6)
    - _Requirements: 3.6_

- [x] 7. Implement the AI_Record_Store
  - [x] 7.1 Implement `copilot/store.py` (`AIRecordStore`)
    - Implement tenant-scoped save/read for suggestions, reconciliation proposals + outcome, chat sessions/turns, automation definitions, automation runs, and audit records, opening every connection via `resolve_connection(registry, catalog, ctx)`; persist `trigger`/`steps`/`action` as canonical JSONB for round-trip equality; store monetary columns as `NUMERIC(28,4)` ⇄ `Decimal`; expose `append_audit` as insert-only with no update/delete path
    - _Requirements: 3.5, 4.6, 6.5, 7.1, 7.2, 7.3, 7.5, 11.3, 11.4, 13.2, 14.1_

  - [x] 7.2 Write property test for tenant-scoped persistence of AI records
    - **# Feature: ai-copilot-dspy, Property 5: AI records are persisted to and returned from the acting tenant scope only** — DB-backed (AI tables applied via the spec-1 template); for any two distinct tenants A and B and any AI record produced under A, the record is persisted within A's scope and is never returned to, readable by, or executable by B (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 3.5, 4.6, 6.5, 7.2, 7.3, 11.4**

  - [x] 7.3 Write property test for resolver-sourced, tenant-isolated grounding and AI-table access
    - **# Feature: ai-copilot-dspy, Property 4: Grounding and AI-table access are tenant-isolated and resolver-sourced** — DB-backed; for any `TenantContext`, every grounding read and every `AI_Table_Set` access goes through the `Connection_Resolver` and resolves within that tenant's schema only, containing no row resolved for any other tenant, regardless of any extra client-supplied field beyond the validated context (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 3.1, 3.2, 3.3, 3.4, 4.1, 5.1, 6.1, 6.2, 8.6, 13.2**

- [x] 8. Checkpoint - grounding and tenant-scoped persistence
  - Ensure all tests pass, ask the user if questions arise.

- [x] 9. Implement the Command_Gate (single mutation gate)
  - [x] 9.1 Implement `copilot/command_gate.py` (`CommandGate`, `ACTION_SCOPES`, `ScopeGatedAction`)
    - Implement `submit(ctx, action)` that maps the action to its required `Operation_Scope` (`ledger:write` for `bookManualJournalEntry`, `invoice:approve` for `overrideAiReconciliation`), denies by default returning `GateResult(submitted=False, authorization_denied=True)` with no submission and no ledger write when the scope is absent; otherwise writes a `COMMAND_SUBMITTED` `AI_Action_Audit_Record` (raising `AuditUnavailableError` to block if the audit store is down) **before** relying on the outcome, then forwards to `ledger_client.commit_transaction` / the override path under `ctx`; derives `user_id`/`tenant_id`/`scopes` solely from `ctx` and passes monetary payload fields as exact `Monetary_String`s (never `float`)
    - _Requirements: 4.4, 5.3, 5.4, 8.3, 8.4, 9.2, 9.3, 9.4, 9.5, 9.6, 10.4, 11.2, 14.4_

  - [x] 9.2 Write property test for scope-gated command routing
    - **# Feature: ai-copilot-dspy, Property 7: Scope-gated actions are routed through the command path or denied** — DB-backed; for any action and acting context, the action is submitted through the `Authorized_Command_Path` iff its required scope is present; when absent it is denied before submission with no command and no ledger change; when present the submission carries the action's required fields under the acting context (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 4.4, 5.3, 5.4, 5.5, 6.3, 6.4, 8.3, 8.4, 9.2, 9.3, 9.4, 9.5**

  - [x] 9.3 Write property test for identity derivation from the TenantContext
    - **# Feature: ai-copilot-dspy, Property 8: Acting identity and scopes derive solely from the TenantContext** — fast (faked command path); for any submitted action and any adversarial/extra identity fields in a model output or client input, the `user_id`/`tenant_id`/`scopes` used for submission and authorization equal those of the `Auth_Guard`-produced context and never the injected fields (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 9.6, 10.4**

  - [x] 9.4 Write property test for exact-decimal money end to end
    - **# Feature: ai-copilot-dspy, Property 10: Proposed money is exact decimal end to end** — fast (faked resolver/gate); for any amount across the `NUMERIC(28,4)` domain (both signs, extreme magnitudes), the value read from grounding, proposed in a record, or handed to a command is carried as a `Monetary_String` preserving four fractional digits and is never typed as, parsed into, or routed through a binary float (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 4.5, 8.7, 14.1, 14.2, 14.3, 14.4**

- [x] 10. Implement the Copilot_Engine capabilities
  - [x] 10.1 Implement suggestion capability in `copilot/engine.py`
    - Implement `suggest`/`accept_suggestion`/`list_suggestions`: build grounding for `ctx`, invoke `SuggestionModule` with inputs drawn solely from grounding + request, persist an advisory `Suggestion` (`PENDING`) in the acting tenant's scope writing no ledger table, write a `PRODUCED` audit record (blocking via `AuditUnavailableError` if the store is down), represent proposed amounts as `Monetary_String`, and on acceptance of a `JOURNAL_ENTRY` route a `bookManualJournalEntry` `ScopeGatedAction` through the `Command_Gate` under the accepting context
    - _Requirements: 3.3, 4.1, 4.2, 4.3, 4.4, 4.5, 4.6, 9.1, 11.1, 11.5_

  - [x] 10.2 Implement reconciliation capability in `copilot/engine.py`
    - Implement `propose_reconciliation`/`accept_reconciliation`/`reject_reconciliation`: produce an advisory `Reconciliation_Proposal` derived from grounding (marking nothing reconciled, writing no ledger table), record `ACCEPTED` only on a successful `overrideAiReconciliation` submission through the gate (carrying `bankTransactionId`, `matchedSystemEntityId`, `overrideReason` under `ctx`), deny acceptance before submission when `invoice:approve` is absent, and record `REJECTED` on rejection with no command
    - _Requirements: 5.1, 5.2, 5.3, 5.4, 5.5, 5.6_

  - [x] 10.3 Implement chat capability in `copilot/engine.py`
    - Implement `chat`/`get_session`: produce an answer from the acting tenant's grounding only, persist a `Chat_Turn` in a tenant-scoped `Chat_Session`, route a proposed state-changing action through the `Command_Gate` under `ctx` (recording an authorization-denied outcome on the turn when a required scope is absent while still persisting the turn), and return only sessions resident in the acting tenant's scope
    - _Requirements: 6.1, 6.2, 6.3, 6.4, 6.5_

  - [x] 10.4 Write property test that the copilot never writes ledger tables directly
    - **# Feature: ai-copilot-dspy, Property 6: The copilot never writes ledger tables directly** — DB-backed; for any capability execution that produces/persists advisory output, no row in `events`, `chart_of_accounts`, or `projected_ledger_entries` is created/updated/deleted as a direct effect and no command is submitted merely by producing the advisory output (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 4.2, 4.3, 5.2, 5.6, 9.1**

  - [x] 10.5 Write property test for prompt-injection resistance
    - **# Feature: ai-copilot-dspy, Property 9: Untrusted content cannot alter authorization or trigger commands** — fast (Mock_LM, spied gate); for any untrusted field value (including text purporting to change scope/tenant or bypass the command path), the content is supplied only as a declared data field, the acting context and scope checks remain enforced, and no scope grant, `tenant_id` change, or command submission occurs as a result (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 10.1, 10.2, 10.3, 10.4**

  - [x] 10.6 Write property test for append-only attributed audit on every AI action
    - **# Feature: ai-copilot-dspy, Property 13: Every AI action writes an append-only attributed audit record** — DB-backed; for any produced `Suggestion`/`Reconciliation_Proposal`/`Chat_Turn`/`Automation_Run` and any submitted command, an `AI_Action_Audit_Record` is written in the acting tenant's scope attributing the action to `user_id`/`tenant_id`/capability (and referencing the operation for submissions) before the outcome is relied upon, and no existing audit record is ever updated or deleted (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 11.1, 11.2, 11.3**

  - [x] 10.7 Write property test for fail-closed behavior on grounding/audit unavailability
    - **# Feature: ai-copilot-dspy, Property 14: The copilot fails closed when grounding or audit is unavailable** — DB-backed (with fault injectors); for any copilot request, if the resolver fails to return a connection or the audit store is unavailable when an action would be recorded, the request fails immediately, produces no advisory output, and submits no command (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 3.6, 11.5**

  - [x] 10.8 Write property test for credential and untrusted-text non-leakage
    - **# Feature: ai-copilot-dspy, Property 15: Credentials and untrusted prompt text never leak to logs or records** — fast; for any execution, no `LM_Backend` credential value appears in any log/trace/persisted record, and any log entry covering untrusted content carries a correlation reference rather than the full prompt text or model completion (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 12.1, 12.2, 12.3**

  - [x] 10.9 Write INTEGRATION test for the audited accept flows
    - **INTEGRATION**: `accept_suggestion` → `bookManualJournalEntry` and `accept_reconciliation` → `overrideAiReconciliation` against the real command path with a stubbed ledger, asserting a single audited submission under the acting context (4.4, 5.3, 11.2)
    - _Requirements: 4.4, 5.3, 11.2_

- [x] 11. Checkpoint - all four advisory capabilities and the mutation gate
  - Ensure all tests pass, ask the user if questions arise.

- [x] 12. Implement automation definition persistence and the async runner
  - [x] 12.1 Implement `create_automation`/`list_automations`/`get_automation` in `copilot/engine.py`
    - Persist an `Automation_Definition` (trigger, ordered `DSPy_Module` steps, action) in the acting tenant's scope via the resolver, recording `required_scope` when the action maps to a command so scope enforcement is determinable before execution; return only definitions resident in the acting tenant's scope; guarantee a persist-then-read round-trip returns an equal definition
    - _Requirements: 7.1, 7.2, 7.3, 7.4, 7.5_

  - [x] 12.2 Implement `copilot/automation.py` (`AutomationRunner`)
    - Implement `trigger`/`_execute`: create an `Automation_Run` in the owning tenant's scope and run the ordered steps asynchronously, reading tenant data only through the resolver for the owning tenant; route a command-mapped step through the `Command_Gate` under the owning context; set exactly one terminal status — `BLOCKED` (with no submission/ledger write) when a required scope is absent, `FAILED` (with no subsequent submission) when a step raises, else `SUCCEEDED`; carry monetary amounts as `Monetary_String`s
    - _Requirements: 8.1, 8.2, 8.3, 8.4, 8.5, 8.6, 8.7_

  - [x] 12.3 Write property test for automation definition round-trip
    - **# Feature: ai-copilot-dspy, Property 11: Automation definitions round-trip exactly** — DB-backed; for any persisted `Automation_Definition`, reading it back returns a definition whose trigger, ordered steps, and action equal those persisted, and when the action maps to a command the recorded `required_scope` equals that operation's required `Operation_Scope` (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 7.1, 7.4, 7.5**

  - [x] 12.4 Write property test for automation run terminal status and safe short-circuiting
    - **# Feature: ai-copilot-dspy, Property 12: Automation runs reach exactly one terminal status with safe short-circuiting** — DB-backed; for any run, the completed run carries exactly one of `SUCCEEDED`/`FAILED`/`BLOCKED`; a step requiring an ungranted scope yields `BLOCKED` with no submission and no ledger write; a step that raises yields `FAILED` with no subsequent submission (Hypothesis, ≥100 iterations)
    - **Validates: Requirements 8.1, 8.2, 8.4, 8.5**

  - [x] 12.5 Write INTEGRATION test for an end-to-end async automation run
    - **INTEGRATION**: trigger one automation whose action maps to a command against a stubbed ledger and assert it produces a single terminal `Automation_Run` with the expected status and audited submission (8.1, 8.2, 8.3)
    - _Requirements: 8.1, 8.2, 8.3_

- [x] 13. Implement the evaluation harness
  - [x] 13.1 Implement `copilot/eval_harness.py`
    - Implement a harness that runs a `Copilot_Capability` over a fixed set of labeled examples with a `Mock_LM` and reports a comparison of produced outputs against expected outputs, contacting no external endpoint
    - _Requirements: 15.4_

  - [x] 13.2 Write EXAMPLE test for the evaluation harness
    - **EXAMPLE**: the harness runs a capability over a fixed labeled set under a `Mock_LM` and reports produced-vs-expected comparisons deterministically (15.4)
    - _Requirements: 15.4_

- [x] 14. Wire the copilot operations into the existing GraphQL schema
  - [x] 14.1 Implement `copilot/graphql.py` and register it on the Strawberry schema
    - Add the copilot Query/Mutation fields (`copilotSuggest`, `copilotAcceptSuggestion`, `copilotProposeReconciliation`, `copilotAcceptReconciliation`, `copilotRejectReconciliation`, `copilotChat`, `copilotCreateAutomation`, `copilotSuggestions`, `copilotChatSession`, `copilotAutomations`), each resolving the acting `TenantContext` via the existing `Auth_Guard`, enforcing the BOLA `tenantId` check via `TenantContextRequired`, delegating to the `CopilotEngine`, and rendering every monetary field as a `Monetary_String`; register the fields on the existing schema in `graphql_schema.py` without modifying the `/ws/chat` human-messaging contract — tying every component into the live perimeter so nothing is orphaned
    - _Requirements: 6.6, 14.1_

  - [x] 14.2 Write EXAMPLE test for perimeter reuse and BOLA enforcement
    - **EXAMPLE**: copilot operations require the `Auth_Guard` and enforce the BOLA `tenantId` check via `TenantContextRequired`, and the `/ws/chat` contract is unchanged (6.6)
    - _Requirements: 6.6_

  - [x] 14.3 Write INTEGRATION test for a copilot operation through the schema
    - **INTEGRATION**: execute `copilotSuggest` through the assembled schema under a valid `TenantContext` (Mock_LM, stubbed command path) and assert an advisory `Suggestion` with `Monetary_String` amounts is returned and audited, with no ledger write (6.6, 4.2)
    - _Requirements: 4.2, 6.6_

- [x] 15. Final checkpoint - copilot wired into the live GraphQL surface
  - Ensure all tests pass, ask the user if questions arise.

## Notes

- Tasks marked with `*` are optional test tasks and can be skipped for a faster MVP, but they encode the design's 15 correctness properties plus the EXAMPLE/EDGE_CASE/SMOKE/INTEGRATION coverage and are recommended.
- Each task references specific requirements acceptance criteria for traceability.
- Property tests use Hypothesis (min 100 iterations) with a deterministic `Mock_LM`, are tagged `# Feature: ai-copilot-dspy, Property N: …`, and are placed close to the implementation they validate so regressions surface early.
- Pure/fast properties (1, 2, 3, 8, 9, 10, 15) run in-process with a `Mock_LM` and faked/spied `Command_Gate`/`Connection_Resolver`; DB-backed properties (4, 5, 6, 7, 11, 12, 13, 14) run against an ephemeral PostgreSQL (Testcontainers or a CI service container) with the AI tables applied via the spec-1 `Tenant_Schema_Template`.
- This spec adds **no migration**: the `AI_Table_Set` is a logical/assumed dependency owned by the spec-1 template and applied through it in DB-backed test fixtures.
- Reused unchanged: the spec-1 `Connection_Resolver`/`TenantContext`, the spec-3 `RBAC_Scope_Guard`, the `Authorized_Command_Path` (`bookManualJournalEntry`/`overrideAiReconciliation`, `ledger_client.commit_transaction`), and the `Auth_Guard`.
- Money is exact `Decimal` / `Monetary_String` over `NUMERIC(28,4)` end to end; no binary float ever represents a monetary value.
- The copilot is advisory-only with a single mutation gate; checkpoints provide incremental validation between the major pillars (config/modules/tables, grounding/store, gate/capabilities, automation/wiring).
- The GraphQL wiring is the final integration step; no component is left orphaned.

## Task Dependency Graph

```json
{
  "waves": [
    { "id": 0, "tasks": ["1.1"] },
    { "id": 1, "tasks": ["1.2", "2.1", "2.2", "3.1", "4.1"] },
    { "id": 2, "tasks": ["3.2", "2.3", "2.4", "4.2", "6.1", "7.1"] },
    { "id": 3, "tasks": ["3.3", "3.4", "3.5", "6.2", "7.2", "7.3", "9.1"] },
    { "id": 4, "tasks": ["9.2", "9.3", "9.4", "10.1"] },
    { "id": 5, "tasks": ["10.2"] },
    { "id": 6, "tasks": ["10.3"] },
    { "id": 7, "tasks": ["12.1", "10.4", "10.5", "10.6", "10.7", "10.8", "10.9"] },
    { "id": 8, "tasks": ["12.2", "13.1", "14.1"] },
    { "id": 9, "tasks": ["12.3", "12.4", "12.5", "13.2", "14.2", "14.3"] }
  ]
}
```
