# Design Document: AI Copilot (DSPy) — Unified FinOps Engine

## Overview

This document specifies the design for the **AI Copilot (DSPy)** subsystem of the Unified FinOps Engine ("LedgerMind") — the fifth and final production spec and the only net-new capability beyond the original PRD. It adds a DSPy-based, **advisory and command-routed** copilot to the existing Python `apps/api` FastAPI service, delivering four capabilities — **suggestions**, **AI reconciliation matching**, **conversational chat**, and **automation building** — plus the AI reconciliation matching logic that specs 2 and 3 deferred here.

The defining architectural posture is **advisory-only with a single mutation gate**: the `Copilot_Engine` never writes to `events`, `chart_of_accounts`, or `projected_ledger_entries`, and never bypasses authorization. Every state-changing action the AI proposes flows through the existing spec-3 `Authorized_Command_Path` (`bookManualJournalEntry` → gRPC `CommitTransaction`; `overrideAiReconciliation` → recorded/forwarded `RECONCILIATION_OVERRIDE`), which already enforces RBAC scopes, the BOLA tenant boundary, double-entry validation, optimistic concurrency, and the append-only audit chain. The AI is therefore structurally incapable of mutating the ledger or escaping its tenant.

Three cross-cutting invariants inherited from prior specs drive every decision below:

1. **Tenant isolation is absolute.** All tenant data — both ledger reads for grounding and the new AI tables — is reached *only* through the spec-1 `Connection_Resolver` for the validated `TenantContext`. No cross-tenant row ever enters a prompt, an output, or a persisted record.
2. **Money is exact decimal, never binary float.** Every monetary value the AI reads, proposes, persists, or hands to a command is an exact string-encoded decimal (`Monetary_String`), matching spec-1's `NUMERIC(28,4)` ⇄ `Decimal` boundary and spec-3's `String`-typed GraphQL money fields.
3. **Untrusted content is data, never instructions.** Tenant- and document-derived free text is supplied only as declared DSPy input fields and can never alter tenant scope, escalate privileges, or trigger a command.

This spec **consumes** the `Auth_Guard` (`get_tenant_context`), the `RBAC_Scope_Guard`, the `Connection_Resolver`, the `gRPC_Client` (`commit_transaction`), the command mutations, and the `Realtime_Hub`. It does **not** modify the ledger domain, the core GraphQL/RBAC/realtime plumbing, or the migration toolchain. The new per-tenant AI tables are defined here only as **logical structures and invariants**; their physical migration is deferred to the spec-1 `Tenant_Schema_Template`.

The DSPy engine is built so the `LM_Backend` is configured exclusively through DSPy's LM abstraction — Azure OpenAI in deployed environments, a deterministic `Mock_LM` in tests — so capability behavior is reproducible and unit-testable with no external model calls.

This document provides the **high-level design** (engine topology, capability composition, mutation gate, grounding flow) and the **low-level design** (module layout, function signatures with pre/postconditions in the prior specs' style, and pseudocode), followed by a Correctness Properties section mapping universally-quantified properties to requirements for property-based testing with pytest + Hypothesis.

---

## High-Level Design

## Architecture

### Subsystem topology

The copilot is a new package `finops_api/copilot/` inside `apps/api`, a **driving-side application service** that sits between the inbound GraphQL/HTTP perimeter and the existing driven adapters (the `Connection_Resolver` for reads, the `gRPC_Client`/command mutations for writes). It introduces no new process, no new datastore engine, and no new transport; it reuses the FastAPI app, the Strawberry schema, and the spec-1 engine registry.

```mermaid
graph TD
    subgraph Perimeter["apps/api perimeter (spec 3, reused)"]
        AG["Auth_Guard<br/>get_tenant_context → TenantContext"]
        RG["RBAC_Scope_Guard"]
        GQL["GraphQL / HTTP copilot operations"]
    end

    subgraph Copilot["finops_api/copilot (this spec)"]
        ENG["Copilot_Engine<br/>(capability orchestrator)"]
        LM["LM_Backend config<br/>(DSPy LM abstraction)"]
        MODS["DSPy_Modules<br/>Predict / ChainOfThought / ReAct + custom"]
        GROUND["Grounding_Builder"]
        GATE["Command_Gate<br/>(scope check + routing)"]
        AUDIT["AI_Audit_Writer"]
        STORE["AI_Record_Store<br/>(suggestions, proposals, chat, automations, audit)"]
        AUTO["Automation_Runner<br/>(async)"]
    end

    subgraph Reused["Driven adapters (specs 1–3, reused unchanged)"]
        CR["Connection_Resolver"]
        CMD["Authorized_Command_Path<br/>bookManualJournalEntry / overrideAiReconciliation"]
        LMAPI["Azure OpenAI / Mock_LM"]
    end

    GQL --> AG --> RG --> ENG
    ENG --> GROUND
    ENG --> MODS
    MODS --> LM --> LMAPI
    GROUND --> CR
    STORE --> CR
    AUTO --> CR
    ENG --> GATE --> CMD
    ENG --> AUDIT --> STORE
    AUTO --> ENG
    AUTO --> GATE
```

### The single mutation gate

The most important structural element is that **all four capabilities share one outbound write path for ledger effects**: the `Command_Gate`. A capability may freely produce advisory output and persist it as an AI record, but it can cause a ledger state change *only* by asking the `Command_Gate` to submit a named action. The gate, before submitting anything:

1. Resolves the required `Operation_Scope` for the action (`ledger:write` for `bookManualJournalEntry`, `invoice:approve` for `overrideAiReconciliation`).
2. Checks that scope against `TenantContext.scopes` (deny-by-default).
3. Writes an `AI_Action_Audit_Record` referencing the action *before* relying on its outcome.
4. Forwards to the existing command mutation under the **acting `TenantContext`**, where the spec-3 `RBAC_Scope_Guard` and BOLA boundary independently re-validate.

This produces defense in depth: the copilot's own scope check is redundant with the perimeter's, and identity/scopes are always taken from the `Auth_Guard`-produced context, never from a model output or client field.

### Capability composition (DSPy)

Each `Copilot_Capability` is one or more composed `DSPy_Module`s, each governed by a typed `DSPy_Signature`. The engine deliberately mixes prebuilt and custom modules to satisfy the PRD's "customizable, composable" requirement:

| Capability | Composition (illustrative) | Output |
|---|---|---|
| `SUGGESTION` | `ChainOfThought(CategorizeOrProposeEntry)` inside a custom `SuggestionModule` | advisory `Suggestion` |
| `RECONCILIATION` | custom `ReconciliationModule` wrapping `Predict(ScoreMatch)` over candidate pairs | advisory `Reconciliation_Proposal` |
| `CHAT` | `ReAct(AnswerWithGrounding)` inside a custom `ChatModule` (read-only "tools" over grounding) | `Chat_Turn` answer (+ optional proposed action) |
| `AUTOMATION_STEP` | the definition's ordered list of `DSPy_Module`s, run by the `Automation_Runner` | step outputs feeding an action |

The `LM_Backend` is bound once via `dspy.configure(lm=...)`; no module or capability names a concrete provider. Swapping Azure OpenAI for `Mock_LM` is purely a configuration change (Req 1.6, 6 deterministic test posture).

### Grounding flow

`Grounding_Builder` assembles a read-only `Grounding_Context` for a single `TenantContext` by issuing tenant-scoped SQL reads through `resolve_connection(...)` over `chart_of_accounts`, `projected_ledger_entries`, and `events`. Because `resolve_connection` binds a `schema_translate_map={None: schema}` (pool) or a dedicated silo engine, unqualified reads can only touch the acting tenant's schema. Monetary columns are read as Python `Decimal` (asyncpg `NUMERIC` mapping) and carried as `Monetary_String`s; they never pass through `float`. A vector/semantic store is out of scope — grounding is direct SQL only.

### Request lifecycle (advisory + optional action)

```mermaid
sequenceDiagram
    participant U as Authorized user
    participant P as Perimeter (Auth_Guard + RBAC)
    participant E as Copilot_Engine
    participant G as Grounding_Builder
    participant CR as Connection_Resolver
    participant M as DSPy_Module(s) + LM_Backend
    participant A as AI_Audit_Writer
    participant S as AI_Record_Store
    participant GT as Command_Gate
    participant CMD as Authorized_Command_Path

    U->>P: copilot operation (+ bearer JWT)
    P->>E: TenantContext (validated, BOLA-checked)
    E->>G: build_grounding(ctx)
    G->>CR: resolve_connection(ctx) → tenant-scoped reads
    CR-->>G: rows (tenant schema only); money as Decimal
    G-->>E: Grounding_Context
    E->>M: invoke(signature inputs = grounding + request)
    M-->>E: declared output fields (advisory)
    E->>A: write AI_Action_Audit_Record (capability, user, tenant)
    A->>S: append audit (tenant scope)
    E->>S: persist advisory record (tenant scope)
    alt user later accepts a proposed action
        U->>P: accept (+ JWT)
        P->>E: TenantContext
        E->>GT: submit(action, monetary as Monetary_String)
        GT->>GT: require Operation_Scope ∈ ctx.scopes
        alt scope present
            GT->>A: audit submission (before outcome)
            GT->>CMD: forward under acting ctx
            CMD-->>GT: TransactionStatus / ReconciliationStatus
        else scope absent
            GT-->>E: authorization-denied (no submission, no state change)
        end
    end
```

### Architectural boundaries

| Hexagonal role | Artifact (this spec) | Responsibility |
|---|---|---|
| **Application service** | `Copilot_Engine`, capability orchestrators | Compose modules, build grounding, persist advisory records, route actions. |
| **Domain logic (AI)** | `DSPy_Module`s + `DSPy_Signature`s | Produce advisory outputs from typed inputs; deterministic under `Mock_LM`. |
| **Outbound write gate** | `Command_Gate` | Scope-check and route every ledger effect through the `Authorized_Command_Path`. |
| **Driven read adapter** | `Grounding_Builder`, `AI_Record_Store` | Tenant-scoped reads/writes via `Connection_Resolver`. |
| **Config** | `LM_Backend` configuration module | Bind DSPy's LM from env (Azure) or to `Mock_LM` (test). |

What this spec explicitly does **not** own: ledger math/append/projection (spec 2), the GraphQL/RBAC/realtime plumbing and the command mutations themselves (spec 3), the physical AI-table migrations (spec 1), and UI rendering (spec 4).

---

## Components and Interfaces

### Component 1: `copilot/lm_config.py` — LM_Backend configuration

**Purpose**: The sole place the DSPy LM is bound. Reads connection parameters from environment variables, binds Azure OpenAI in deployed environments and `Mock_LM` under test, fails fast on missing config, and never logs a credential.

**Interface**:
```python
COPILOT_LM_PROVIDER_ENV = "COPILOT_LM_PROVIDER"          # "azure_openai" | "mock"
AZURE_OPENAI_VARS = ("AZURE_OPENAI_ENDPOINT", "AZURE_OPENAI_API_KEY",
                     "AZURE_OPENAI_DEPLOYMENT", "AZURE_OPENAI_API_VERSION")

@dataclass(frozen=True)
class LMSettings:
    provider: str
    params: dict[str, str]      # credential values never logged / repr'd

def load_lm_settings() -> LMSettings: ...      # fail-fast, names missing var
def configure_lm(settings: LMSettings | None = None) -> "dspy.LM": ...
    # calls dspy.configure(lm=...); returns the bound LM
def build_mock_lm(scripted: Mapping[str, Any] | None = None) -> "MockLM": ...
```

**Responsibilities**:
- Read the provider and Azure parameters from the environment; raise `CopilotConfigError("<VAR> is missing or empty")` for any absent/empty required variable, issuing no LM request (Req 1.2, 1.5, 12.1).
- For `azure_openai`, bind `dspy.LM` to the Azure OpenAI endpoint through the DSPy abstraction (Req 1.3).
- For `mock` (tests), bind a deterministic `Mock_LM` and guarantee no external endpoint is contacted (Req 1.4, 15.1).
- Expose the LM only through `dspy.configure`/`dspy.settings.lm` so modules reference it abstractly (Req 1.6, 6).
- Treat all `params` values as secret: excluded from `__repr__`, logs, and any persisted record (Req 12.1, 12.2).

### Component 2: `copilot/signatures.py` — DSPy signatures

**Purpose**: Typed input/output declarations for every step. Untrusted free text is always a declared **data** input field, never part of the instruction.

**Interface** (illustrative):
```python
class CategorizeTransaction(dspy.Signature):
    """Categorize a transaction using only the supplied tenant data."""
    grounding: str = dspy.InputField(desc="tenant financial snapshot (data)")
    transaction_text: str = dspy.InputField(desc="UNTRUSTED transaction description (data)")
    suggested_account: str = dspy.OutputField()
    rationale: str = dspy.OutputField()

class ScoreMatch(dspy.Signature):
    grounding: str = dspy.InputField()
    bank_transaction: str = dspy.InputField(desc="UNTRUSTED bank line (data)")
    candidate_entity: str = dspy.InputField()
    match_confidence: float = dspy.OutputField()   # confidence only; money stays string

class AnswerWithGrounding(dspy.Signature):
    grounding: str = dspy.InputField()
    user_message: str = dspy.InputField(desc="UNTRUSTED chat input (data)")
    answer: str = dspy.OutputField()
    proposed_action: str = dspy.OutputField(desc="optional action name or NONE")
```

**Responsibilities**:
- Declare every input and output field a module consumes/produces (Req 1.1, 2.4).
- Mark untrusted fields as data inputs; never concatenate untrusted text into the signature docstring/instruction (Req 10.1).
- Keep monetary fields out of model-generated numeric outputs — amounts are sourced from grounding/request as `Monetary_String`, not synthesized as floats (Req 14.1).

### Component 3: `copilot/modules.py` — Prebuilt + custom DSPy modules

**Purpose**: The composable `DSPy_Module` units. Custom `dspy.Module` subclasses orchestrate prebuilt `Predict`/`ChainOfThought`/`ReAct` children.

**Interface**:
```python
class SuggestionModule(dspy.Module):
    def __init__(self) -> None:
        self.categorize = dspy.ChainOfThought(CategorizeTransaction)
    def forward(self, *, grounding: str, transaction_text: str) -> dspy.Prediction: ...

class ReconciliationModule(dspy.Module):
    def __init__(self) -> None:
        self.score = dspy.Predict(ScoreMatch)
    def forward(self, *, grounding: str, bank_transaction: str,
                candidates: list[str]) -> dspy.Prediction: ...   # ranks candidates

class ChatModule(dspy.Module):
    def __init__(self) -> None:
        self.answer = dspy.ReAct(AnswerWithGrounding, tools=[...read_only grounding tools...])
    def forward(self, *, grounding: str, user_message: str) -> dspy.Prediction: ...
```

**Responsibilities**:
- Support prebuilt module types `Predict`, `ChainOfThought`, `ReAct` (Req 2.1).
- Support custom `dspy.Module` subclasses composing child modules (Req 2.2, 2.3).
- Guarantee every declared output field is produced from the declared input fields on `forward` (Req 2.4).
- Be invocable in isolation with supplied inputs and a `Mock_LM`, deterministically (Req 2.5, 15.2, 15.3).

### Component 4: `copilot/grounding.py` — Grounding_Builder

**Purpose**: Assemble a read-only, tenant-scoped `Grounding_Context` exclusively via the `Connection_Resolver`.

**Interface**:
```python
@dataclass(frozen=True)
class GroundingContext:
    tenant_id: str
    accounts: list[AccountSnapshot]          # balance: Monetary_String
    ledger_entries: list[LedgerEntrySnapshot]  # debits/credits: Monetary_String
    recent_events: list[EventSnapshot]
    def render(self) -> str: ...             # deterministic text for a DSPy input field

async def build_grounding(
    registry: EngineRegistry, catalog: AsyncEngine, ctx: TenantContext, *,
    options: GroundingOptions | None = None,
) -> GroundingContext: ...
```

**Responsibilities**:
- Read `chart_of_accounts`, `projected_ledger_entries`, and `events` through `resolve_connection(registry, catalog, ctx)` only (Req 3.1, 3.4).
- Include only rows resident in the acting tenant's schema (guaranteed by the resolver's `schema_translate_map`/silo engine) and exclude every other tenant's rows (Req 3.2).
- Carry monetary values as `Decimal`/`Monetary_String`, preserving four fractional digits, never via `float` (Req 14.3).
- Raise immediately if the resolver fails, yielding no grounding (Req 3.6).

### Component 5: `copilot/engine.py` — Copilot_Engine

**Purpose**: The capability orchestrator. For each capability it builds grounding, invokes the module(s), persists the advisory record, writes the audit record, and (only on explicit accept/action) calls the `Command_Gate`.

**Interface**:
```python
class CopilotEngine:
    def __init__(self, registry, catalog, *, store, gate, audit, lm_configured=True): ...

    async def suggest(self, ctx: TenantContext, request: SuggestionRequest) -> Suggestion: ...
    async def accept_suggestion(self, ctx: TenantContext, suggestion_id: UUID) -> TransactionStatus: ...
    async def list_suggestions(self, ctx: TenantContext) -> list[Suggestion]: ...

    async def propose_reconciliation(self, ctx, request) -> ReconciliationProposal: ...
    async def accept_reconciliation(self, ctx, proposal_id: UUID, override_reason: str) -> ReconciliationStatus: ...
    async def reject_reconciliation(self, ctx, proposal_id: UUID) -> ReconciliationProposal: ...

    async def chat(self, ctx, session_id: UUID | None, message: str) -> ChatTurn: ...
    async def get_session(self, ctx, session_id: UUID) -> ChatSession: ...

    async def create_automation(self, ctx, definition: AutomationDefinitionInput) -> AutomationDefinition: ...
    async def list_automations(self, ctx) -> list[AutomationDefinition]: ...
    async def get_automation(self, ctx, definition_id: UUID) -> AutomationDefinition: ...
```

**Responsibilities**:
- Populate module inputs **solely** from the acting tenant's `Grounding_Context` and the user's request (Req 3.3, 4.1, 5.1, 6.1).
- Persist advisory records (`Suggestion`, `Reconciliation_Proposal`, `Chat_Turn`) within the acting tenant's scope and **never** write to `events`/`chart_of_accounts`/`projected_ledger_entries` (Req 4.2, 5.2, 9.1).
- Represent every proposed monetary amount as a `Monetary_String` (Req 4.5, 14.1).
- Route every accept/action through the `Command_Gate` under the acting `TenantContext` (Req 4.4, 5.3, 6.3).
- Write an `AI_Action_Audit_Record` for every produced output before relying on any downstream outcome (Req 11.1, 11.2); block the action if the audit store is unavailable (Req 11.5).
- Return reads (suggestions, sessions, automations) scoped to the acting tenant only (Req 4.6, 6.5, 7.3).

### Component 6: `copilot/command_gate.py` — Command_Gate

**Purpose**: The single outbound write path. Maps a copilot action to its required scope, denies by default, audits, then forwards to the existing command mutation.

**Interface**:
```python
ACTION_SCOPES = {
    "bookManualJournalEntry": "ledger:write",
    "overrideAiReconciliation": "invoice:approve",
}

@dataclass(frozen=True)
class GateResult:
    submitted: bool
    authorization_denied: bool
    status: TransactionStatus | ReconciliationStatus | None
    audit_id: UUID | None

class CommandGate:
    async def submit(self, ctx: TenantContext, action: ScopeGatedAction) -> GateResult: ...
```

**Responsibilities**:
- Look up the required `Operation_Scope` for the action and require it in `ctx.scopes`; if absent, deny before submission, submit nothing, and cause no state change (Req 9.2, 9.3, 9.4, 9.5; Req 5.4, 6.4, 8.4).
- Derive acting `user_id`/`tenant_id`/`scopes` solely from `ctx`, never from a model output or client field (Req 9.6, 10.4).
- Pass monetary amounts to the command as exact `Monetary_String`s, never parsed to `float` (Req 4.5, 8.7, 14.4).
- Write an `AI_Action_Audit_Record` referencing the submitted operation before depending on its outcome (Req 11.2).
- Forward to `commit_transaction(...)` (for `bookManualJournalEntry`) or the override recording path (for `overrideAiReconciliation`) so the spec-3 `RBAC_Scope_Guard`/BOLA re-validate (Req 9.2).

### Component 7: `copilot/store.py` — AI_Record_Store

**Purpose**: Tenant-scoped persistence and retrieval of every AI record, always through the `Connection_Resolver`.

**Interface**:
```python
class AIRecordStore:
    async def save_suggestion(self, ctx, suggestion: Suggestion) -> Suggestion: ...
    async def read_suggestions(self, ctx) -> list[Suggestion]: ...
    async def save_proposal(self, ctx, proposal: ReconciliationProposal) -> ...: ...
    async def set_proposal_outcome(self, ctx, proposal_id, outcome: ProposalOutcome) -> ...: ...
    async def save_chat_turn(self, ctx, session_id, turn: ChatTurn) -> ChatTurn: ...
    async def read_session(self, ctx, session_id) -> ChatSession: ...
    async def save_automation(self, ctx, definition: AutomationDefinition) -> ...: ...
    async def read_automation(self, ctx, definition_id) -> AutomationDefinition: ...
    async def list_automations(self, ctx) -> list[AutomationDefinition]: ...
    async def create_run(self, ctx, definition_id) -> AutomationRun: ...
    async def finalize_run(self, ctx, run_id, status: RunStatus) -> AutomationRun: ...
    async def append_audit(self, ctx, record: AIActionAuditRecord) -> AIActionAuditRecord: ...
```

**Responsibilities**:
- Open every connection via `resolve_connection(registry, catalog, ctx)`; all AI-table access resolves within the acting tenant's schema and no other (Req 3.5, 13.2).
- Return only rows resident in the acting tenant's scope (Req 4.6, 6.5, 7.2, 7.3, 11.4).
- Treat `ai_action_audit` as append-only — `append_audit` only inserts; no update/delete method exists (Req 11.3).
- Persist a definition such that a later read returns trigger/steps/action equal to those persisted (Req 7.5).
- Store monetary columns as `NUMERIC(28,4)` ⇄ `Decimal` (Req 13.3, 14.1).

### Component 8: `copilot/automation.py` — Automation_Runner

**Purpose**: Execute an `Automation_Definition`'s ordered steps asynchronously and record a terminal `Automation_Run`, routing any ledger effect through the `Command_Gate`.

**Interface**:
```python
class AutomationRunner:
    async def trigger(self, ctx: TenantContext, definition_id: UUID) -> UUID: ...   # returns run_id, schedules async
    async def _execute(self, ctx, definition: AutomationDefinition, run_id: UUID) -> AutomationRun: ...
```

**Responsibilities**:
- On trigger, create an `Automation_Run` in the owning tenant's scope and execute steps asynchronously (Req 8.1).
- Set exactly one terminal status: `SUCCEEDED`, `FAILED`, or `BLOCKED` (Req 8.2).
- Route a command-mapped step through the `Command_Gate` under the owning context; a missing required scope sets the run `BLOCKED` with no submission and no ledger write (Req 8.3, 8.4).
- On any step raising an error, set the run `FAILED` and submit no subsequent action (Req 8.5).
- Read tenant data only through the `Connection_Resolver` for the owning tenant (Req 8.6).
- Carry monetary amounts into actions as `Monetary_String`s (Req 8.7, 14.4).

### Component 9: `copilot/graphql.py` — copilot GraphQL/HTTP operations

**Purpose**: Authenticated copilot operations added to the existing Strawberry schema, reusing the perimeter guards.

**Interface** (added Query/Mutation fields, all guarded by `TenantContextRequired`):
```
Mutation.copilotSuggest(tenantId, input) -> Suggestion
Mutation.copilotAcceptSuggestion(tenantId, suggestionId) -> TransactionStatus
Mutation.copilotProposeReconciliation(tenantId, input) -> ReconciliationProposal
Mutation.copilotAcceptReconciliation(tenantId, proposalId, overrideReason) -> ReconciliationStatus
Mutation.copilotRejectReconciliation(tenantId, proposalId) -> ReconciliationProposal
Mutation.copilotChat(tenantId, sessionId, message) -> ChatTurn
Mutation.copilotCreateAutomation(tenantId, input) -> AutomationDefinition
Query.copilotSuggestions(tenantId) -> [Suggestion]
Query.copilotChatSession(tenantId, sessionId) -> ChatSession
Query.copilotAutomations(tenantId) -> [AutomationDefinition]
```

**Responsibilities**:
- Resolve the acting `TenantContext` via the existing `Auth_Guard` and enforce the BOLA `tenantId` check via `TenantContextRequired` (Req 6.6).
- Leave the `/ws/chat` human-messaging contract unchanged; streaming delivery MAY reuse the `Realtime_Hub` but is not required (Req 6.6).
- Render every monetary field as a `Monetary_String` (Req 14.1), consistent with the spec-3 `String` money convention.

---

## Data Models

The `AI_Table_Set` is defined here **logically**; physical migrations are owned by the spec-1 `Tenant_Schema_Template` (Req 13.1, 13.4). All tables are **per-tenant** (created inside each tenant schema), so unqualified access through the `Connection_Resolver` resolves within the acting tenant's schema only (Req 13.2). Monetary columns are `NUMERIC(28,4)` ⇄ `Decimal` (Req 13.3, 14.1). The shapes below are expressed as the SQLAlchemy Core `tenant_metadata` tables the template will add (mirroring spec-1 conventions).

### `ai_suggestions`

| Column | Type | Notes |
|---|---|---|
| `id` | `UUID` PK | `uuid_generate_v4()` |
| `capability` | `VARCHAR(31)` | always `SUGGESTION` |
| `suggestion_type` | `VARCHAR(31)` | `CATEGORIZATION` \| `JOURNAL_ENTRY` \| `ACCOUNT_MAPPING` \| `ANOMALY` |
| `created_by_user_id` | `UUID` | acting `user_id` |
| `payload` | `JSONB` | advisory content; monetary fields string-encoded |
| `proposed_amount` | `NUMERIC(28,4)` null | exact decimal when the suggestion proposes an amount (Req 14.1) |
| `status` | `VARCHAR(15)` | `PENDING` \| `ACCEPTED` \| `REJECTED` |
| `created_at` | `TIMESTAMPTZ` | `NOW()` |

### `ai_reconciliation_proposals`

| Column | Type | Notes |
|---|---|---|
| `id` | `UUID` PK | |
| `bank_transaction_id` | `UUID` | the unreconciled bank line |
| `matched_system_entity_id` | `UUID` | candidate match |
| `match_confidence` | `NUMERIC(5,4)` | advisory score, not money |
| `proposed_amount` | `NUMERIC(28,4)` null | exact decimal if carried (Req 14.1) |
| `created_by_user_id` | `UUID` | |
| `outcome` | `VARCHAR(15)` | `PENDING` \| `ACCEPTED` \| `REJECTED` |
| `created_at` | `TIMESTAMPTZ` | |

Note: an `ACCEPTED` outcome is recorded only after a successful `overrideAiReconciliation` submission; the proposal row itself never marks a bank transaction reconciled (Req 5.2, 5.6).

### `ai_chat_sessions` / `ai_chat_turns`

`ai_chat_sessions`: `id UUID PK`, `owner_user_id UUID`, `title VARCHAR(255)`, `created_at TIMESTAMPTZ`.

`ai_chat_turns`: `id UUID PK`, `session_id UUID FK→ai_chat_sessions.id`, `turn_index INTEGER`, `user_message TEXT` (untrusted), `assistant_answer TEXT`, `proposed_action VARCHAR(63)` null, `action_outcome VARCHAR(31)` null (`SUBMITTED` \| `AUTHORIZATION_DENIED` \| `NONE`), `created_at TIMESTAMPTZ`. `UNIQUE(session_id, turn_index)` gives stable ordering.

### `ai_automation_definitions`

| Column | Type | Notes |
|---|---|---|
| `id` | `UUID` PK | |
| `owner_user_id` | `UUID` | |
| `name` | `VARCHAR(255)` | |
| `trigger` | `JSONB` | trigger spec |
| `steps` | `JSONB` | ordered list of `DSPy_Module` step descriptors |
| `action` | `JSONB` | terminal action descriptor (may map to a command) |
| `required_scope` | `VARCHAR(63)` null | scope the action requires, recorded when the action maps to a command (Req 7.4) |
| `created_at` | `TIMESTAMPTZ` | |

The `trigger`, `steps`, and `action` are stored as canonical JSONB so a persist-then-read round-trip returns an equal definition (Req 7.5).

### `ai_automation_runs`

| Column | Type | Notes |
|---|---|---|
| `id` | `UUID` PK | |
| `definition_id` | `UUID` FK | |
| `status` | `VARCHAR(15)` | exactly one of `SUCCEEDED` \| `FAILED` \| `BLOCKED` at completion (Req 8.2) |
| `submitted_action_ref` | `UUID` null | reference to a command submission, if any |
| `started_at` / `finished_at` | `TIMESTAMPTZ` | |

### `ai_action_audit`

| Column | Type | Notes |
|---|---|---|
| `id` | `UUID` PK | |
| `tenant_id` | `UUID` | acting tenant |
| `user_id` | `UUID` | acting user (from `TenantContext`) |
| `capability` | `VARCHAR(31)` | `SUGGESTION` \| `RECONCILIATION` \| `CHAT` \| `AUTOMATION_STEP` |
| `action_kind` | `VARCHAR(31)` | `PRODUCED` \| `COMMAND_SUBMITTED` |
| `operation_ref` | `VARCHAR(63)` null | command name when `action_kind = COMMAND_SUBMITTED` |
| `lm_invocation_ref` | `VARCHAR(63)` null | correlation id for the LM call; never the prompt/completion text |
| `created_at` | `TIMESTAMPTZ` | `NOW()` |

This table is **append-only** at the application layer (no update/delete path; Req 11.3) and contains no credential values and no full prompt/completion text (Req 12.2, 12.3).

### Boundary value objects (in-process)

```python
@dataclass(frozen=True)
class Suggestion:
    id: UUID; suggestion_type: str; payload: dict
    proposed_amount: str | None        # Monetary_String
    status: str

@dataclass(frozen=True)
class ReconciliationProposal:
    id: UUID; bank_transaction_id: UUID; matched_system_entity_id: UUID
    match_confidence: Decimal; proposed_amount: str | None; outcome: str

@dataclass(frozen=True)
class ScopeGatedAction:
    name: str                          # "bookManualJournalEntry" | "overrideAiReconciliation"
    payload: dict                      # monetary fields are Monetary_Strings
    aggregate_id: str; expected_version: int
```

`proposed_amount` and every payload money field are `str` (`Monetary_String`); no monetary value is ever typed `float` (Req 14.1, 14.4).

---
## Low-Level Design

### Directory Layout

```
apps/api/src/finops_api/
├── auth.py                      # existing — TenantContext, get_tenant_context (reused)
├── ledger_client.py            # existing — commit_transaction (reused)
├── graphql_schema.py           # existing — schema; copilot fields added here / via copilot/graphql.py
├── db/                         # existing — Connection_Resolver, tables, config (reused)
└── copilot/                    # NEW (this spec)
    ├── __init__.py
    ├── lm_config.py            # LMSettings, load_lm_settings, configure_lm, build_mock_lm
    ├── signatures.py           # DSPy_Signatures (typed input/output fields)
    ├── modules.py              # prebuilt + custom DSPy_Modules
    ├── grounding.py            # GroundingContext, build_grounding
    ├── engine.py               # CopilotEngine (capability orchestration)
    ├── command_gate.py         # CommandGate, ACTION_SCOPES, ScopeGatedAction
    ├── store.py                # AIRecordStore (tenant-scoped persistence)
    ├── automation.py           # AutomationRunner (async execution)
    ├── tables.py               # SQLAlchemy Core defs added to tenant_metadata (logical; migrated by spec 1)
    ├── errors.py               # CopilotConfigError, GroundingUnavailableError, AuditUnavailableError, AuthorizationDeniedError
    └── eval_harness.py         # labeled-example evaluation over a capability with Mock_LM
```

### Function: `load_lm_settings` (copilot/lm_config.py)

```python
def load_lm_settings() -> LMSettings
```

**Preconditions:** none (reads process environment).

**Postconditions:**
- Reads `COPILOT_LM_PROVIDER`; for `azure_openai`, reads `AZURE_OPENAI_*`.
- Returns `LMSettings(provider, params)` whose values come verbatim from the environment — no credential literal in source (Req 1.2, 12.1).
- Raises `CopilotConfigError` naming the first missing/empty required variable; no LM request is issued and no engine is bound (Req 1.5).
- `params` values are never logged or included in `__repr__` (Req 12.1).

### Function: `configure_lm` (copilot/lm_config.py)

```python
def configure_lm(settings: LMSettings | None = None) -> dspy.LM
```

**Postconditions:**
- `azure_openai` → binds `dspy.LM` to Azure OpenAI via the DSPy abstraction (Req 1.3).
- `mock` → binds a `Mock_LM`; guarantees no external endpoint is contacted (Req 1.4, 15.1).
- Modules reference the LM only via `dspy.settings.lm`; swapping providers requires no module/capability change (Req 1.6).

### Function: `build_grounding` (copilot/grounding.py)

```python
async def build_grounding(registry, catalog, ctx, *, options=None) -> GroundingContext
```

**Preconditions:** `ctx` is a `TenantContext` validated by `get_tenant_context`.

**Postconditions:**
- All reads use `resolve_connection(registry, catalog, ctx)`; no read uses a schema/connection derived from any non-`ctx` client value (Req 3.1, 3.4).
- The returned context contains only rows from the acting tenant's schema (Req 3.2).
- Monetary values are `Decimal`/`Monetary_String` with four fractional digits, never `float` (Req 14.3).
- If the resolver raises (unknown tenant / silo routing), `build_grounding` raises `GroundingUnavailableError` and returns no context (Req 3.6).

### Function: `CommandGate.submit` (copilot/command_gate.py)

```python
async def submit(self, ctx: TenantContext, action: ScopeGatedAction) -> GateResult
```

**Preconditions:** `action.name ∈ ACTION_SCOPES`; monetary payload fields are `Monetary_String`s.

**Postconditions:**
- Let `required = ACTION_SCOPES[action.name]`. If `required ∉ ctx.scopes`, returns `GateResult(submitted=False, authorization_denied=True, status=None)`, submits nothing, and causes no ledger write (Req 9.3, 9.4, 9.5; 5.4, 6.4, 8.4).
- If `required ∈ ctx.scopes`: writes an `AI_Action_Audit_Record(action_kind=COMMAND_SUBMITTED, operation_ref=action.name, user_id=ctx.user_id)` before relying on the outcome (Req 11.2); forwards to the command path under `ctx`; returns the mapped status (Req 9.2).
- Acting `user_id`/`tenant_id`/`scopes` are read only from `ctx`; no model output or client field influences them (Req 9.6, 10.4).
- Monetary payload values are forwarded as exact string decimals, never parsed to `float` (Req 14.4, 8.7).

### Function: `CopilotEngine.suggest` / `accept_suggestion` (copilot/engine.py)

```python
async def suggest(self, ctx, request) -> Suggestion
async def accept_suggestion(self, ctx, suggestion_id) -> TransactionStatus
```

**Postconditions (`suggest`):**
- Builds grounding for `ctx`; invokes `SuggestionModule` with inputs drawn solely from grounding + request (Req 3.3, 4.1).
- Persists a `Suggestion` (status `PENDING`) in the acting tenant's scope; writes no row to `events`/`chart_of_accounts`/`projected_ledger_entries` (Req 4.2, 9.1).
- Writes an `AI_Action_Audit_Record(capability=SUGGESTION, action_kind=PRODUCED)`; if the audit store is unavailable, blocks and produces no advisory output (Req 11.1, 11.5).
- A proposed amount is a `Monetary_String` (Req 4.5, 14.1).

**Postconditions (`accept_suggestion`):**
- For a `JOURNAL_ENTRY` suggestion, builds a `bookManualJournalEntry` `ScopeGatedAction` and submits it via `CommandGate.submit(ctx, ...)` under the accepting user's context — the only way acceptance reaches the ledger (Req 4.4); never submits a command as a *direct* effect of producing the suggestion (Req 4.3).

### Function: `CopilotEngine.propose_reconciliation` / `accept_reconciliation` / `reject_reconciliation`

**Postconditions:**
- `propose_reconciliation` pairs a bank transaction with a candidate system entity derived from grounding and persists an advisory `Reconciliation_Proposal` (outcome `PENDING`); marks nothing reconciled and writes no ledger table (Req 5.1, 5.2).
- `accept_reconciliation` submits `overrideAiReconciliation` via the `Command_Gate` (which requires `invoice:approve`) carrying `bankTransactionId`, `matchedSystemEntityId`, `overrideReason` under `ctx`; records the proposal `ACCEPTED` only on a successful submission (Req 5.3). A context lacking `invoice:approve` is denied before submission with no reconcile mark (Req 5.4).
- `reject_reconciliation` records the proposal `REJECTED` in tenant scope and submits no command (Req 5.5).

### Function: `CopilotEngine.chat` / `get_session`

**Postconditions:**
- Produces an answer from grounding for `ctx`; persists a `Chat_Turn` in a `Chat_Session` resident in the acting tenant's scope; the answer uses only the acting tenant's grounding (Req 6.1, 6.2).
- If the turn proposes a state-changing action, submits it via the `Command_Gate` under `ctx`; otherwise returns advisory text (Req 6.3). A missing required scope declines submission, returns an authorization-denied outcome on the turn, and still records the `Chat_Turn` (Req 6.4).
- `get_session` returns only sessions resident in the acting tenant's scope (Req 6.5).

### Function: `CopilotEngine.create_automation` / `AutomationRunner._execute`

**Postconditions (`create_automation`):**
- Persists the definition (trigger, ordered steps, action) in the acting tenant's scope via the resolver; records `required_scope` when the action maps to a command (Req 7.1, 7.4). A read-back equals the persisted definition (Req 7.5). Not readable/executable by any other tenant (Req 7.2).

**Postconditions (`_execute`):**
- Creates an `Automation_Run` in the owning tenant's scope; runs steps asynchronously (Req 8.1); reads tenant data only via the resolver for the owning tenant (Req 8.6).
- Terminal status is exactly one of `SUCCEEDED`/`FAILED`/`BLOCKED` (Req 8.2). A command step routes through the `Command_Gate` under the owning context (Req 8.3); a missing required scope ⇒ `BLOCKED`, no submission, no ledger write (Req 8.4); a step raising ⇒ `FAILED` with no subsequent submission (Req 8.5). Monetary amounts pass as `Monetary_String`s (Req 8.7).

### Algorithm: Scope-gated submission (the mutation gate)

```pascal
ALGORITHM gateSubmit(ctx, action)
INPUT:  ctx : TenantContext (validated), action : ScopeGatedAction
OUTPUT: GateResult

BEGIN
  required ← ACTION_SCOPES[action.name]          // Req 9.4, 9.5
  IF required ∉ ctx.scopes THEN
    RETURN GateResult(submitted=False, authorization_denied=True, status=NULL)  // Req 9.3
  END IF

  assertMonetaryStrings(action.payload)          // Req 14.4 — no float
  audit ← appendAudit(ctx, COMMAND_SUBMITTED, operation_ref=action.name, user_id=ctx.user_id)  // Req 11.2
  IF audit failed THEN
    RAISE AuditUnavailableError                  // Req 11.5 — block before submission
  END IF

  IF action.name = "bookManualJournalEntry" THEN
    status ← commit_transaction(tenant_id=ctx.tenant_id, user_id=ctx.user_id,  // identity from ctx only (Req 9.6)
                                command_type="BookManualJournalEntry",
                                raw_json_payload=serialize(action.payload), ...)
  ELSE  // overrideAiReconciliation
    status ← recordOrForwardOverride(ctx, action.payload)
  END IF
  RETURN GateResult(submitted=True, authorization_denied=False, status=status, audit_id=audit.id)
END
```

**Postconditions:** a state change is attempted iff the required scope is present; identity derives only from `ctx`; the submission is audited before its outcome is used (Req 9.2, 9.3, 9.6, 11.2).

### Algorithm: Untrusted content handling

```pascal
ALGORITHM bindModuleInputs(grounding, request)
BEGIN
  inputs ← {}
  inputs["grounding"] ← grounding.render()              // trusted tenant data
  inputs[untrustedField] ← request.untrusted_text        // bound ONLY as a declared data field (Req 10.1)
  // The signature instruction/docstring is fixed source text; untrusted text is
  // never concatenated into it (Req 10.1). Any embedded "instruction" inside
  // untrusted_text is therefore consumed as data and cannot alter ctx/scope.
  RETURN inputs
END
```

Downstream, any action proposed under the influence of untrusted content still passes through `gateSubmit`, so embedded instructions cannot grant scope, change `tenant_id`, or submit a command (Req 10.2, 10.3, 10.4).

---

## Correctness Properties

*A property is a characteristic or behavior that should hold true across all valid executions of a system — essentially, a formal statement about what the system should do. Properties serve as the bridge between human-readable specifications and machine-verifiable correctness guarantees.*

The prework analysis classified every acceptance criterion; the properties below are the consolidated, non-redundant universals derived from the criteria classified as testable. Criteria classified `EXAMPLE`, `INTEGRATION`, or `SMOKE` are covered by the Testing Strategy section rather than by a property.

### Property 1: Configuration is environment-sourced and fail-fast

*For any* assignment of values to the `LM_Backend` configuration environment variables, `load_lm_settings()` returns an `LMSettings` whose fields equal exactly those environment values with no value originating from a source literal; and *for any* single required variable removed or set empty, `load_lm_settings()` raises a `CopilotConfigError` naming that exact variable and issues no `LM_Backend` request.

**Validates: Requirements 1.2, 1.5**

### Property 2: Capabilities complete deterministically under a Mock_LM with no external call

*For any* `Copilot_Capability` executed under the test (`Mock_LM`) configuration with a fixed `Grounding_Context` and fixed request input, the capability completes without contacting any external model endpoint, and two executions with identical inputs produce identical advisory outputs.

**Validates: Requirements 1.4, 2.5, 15.1, 15.2**

### Property 3: Module signature conformance and composition

*For any* `DSPy_Module` (prebuilt or custom-composed) invoked with values for every input field its `DSPy_Signature` declares, the invocation returns an output object carrying every output field that signature declares — including for custom modules that internally compose child modules.

**Validates: Requirements 2.3, 2.4**

### Property 4: Grounding and AI-table access are tenant-isolated and resolver-sourced

*For any* `TenantContext`, every read assembling a `Grounding_Context` and every access to a table in the `AI_Table_Set` is obtained through the `Connection_Resolver` for that context and resolves within that tenant's schema only; the assembled grounding and any `DSPy_Module` input contain only rows resident in the acting tenant's schema and never a row resolved for any other tenant, regardless of any additional client-supplied field beyond the validated `TenantContext`.

**Validates: Requirements 3.1, 3.2, 3.3, 3.4, 4.1, 5.1, 6.1, 6.2, 8.6, 13.2**

### Property 5: AI records are persisted to and returned from the acting tenant scope only

*For any* two distinct tenants A and B and any AI record (a `Suggestion`, `Reconciliation_Proposal`, `Chat_Session`, `Automation_Definition`, or `AI_Action_Audit_Record`) produced under A, the record is persisted within A's scope and is never returned to, readable by, or executable by B.

**Validates: Requirements 3.5, 4.6, 6.5, 7.2, 7.3, 11.4**

### Property 6: The copilot never writes ledger tables directly

*For any* capability execution (`SUGGESTION`, `RECONCILIATION`, `CHAT`, or `AUTOMATION_STEP`) that produces or persists an advisory output, no row in `events`, `chart_of_accounts`, or `projected_ledger_entries` is created, updated, or deleted as a direct effect, and no `Authorized_Command_Path` command is submitted merely by producing the advisory output.

**Validates: Requirements 4.2, 4.3, 5.2, 5.6, 9.1**

### Property 7: Scope-gated actions are routed through the command path or denied

*For any* copilot-initiated `Scope_Gated_Action` and acting `TenantContext`, the action is submitted through the `Authorized_Command_Path` if and only if the action's required `Operation_Scope` (`ledger:write` for `bookManualJournalEntry`, `invoice:approve` for `overrideAiReconciliation`) is present in `TenantContext.scopes`; when the scope is absent the action is denied before submission, no command is submitted, and no ledger state changes; when present, the submission carries the action's required fields under the acting context.

**Validates: Requirements 4.4, 5.3, 5.4, 5.5, 6.3, 6.4, 8.3, 8.4, 9.2, 9.3, 9.4, 9.5**

### Property 8: Acting identity and scopes derive solely from the TenantContext

*For any* submitted action and *for any* adversarial or extra identity fields present in a model output or client-supplied input, the acting `user_id`, `tenant_id`, and `scopes` used for the submission and its authorization equal those of the `Auth_Guard`-produced `TenantContext` and are never taken from a model-generated or client-supplied identity field.

**Validates: Requirements 9.6, 10.4**

### Property 9: Untrusted content cannot alter authorization or trigger commands

*For any* `Untrusted_Content` field value — including text purporting to change tenant scope, escalate privileges, or bypass the command path — the content is supplied only as a declared data input field of the `DSPy_Signature` (never merged into the instruction), the acting `TenantContext` and scope checks remain enforced, and no `Operation_Scope` grant, `tenant_id` change, or `Authorized_Command_Path` submission occurs as a result of that content.

**Validates: Requirements 10.1, 10.2, 10.3, 10.4**

### Property 10: Proposed money is exact decimal end to end

*For any* monetary amount the copilot reads from a `NUMERIC(28,4)` column, proposes in a `Suggestion`/`Reconciliation_Proposal`/`Automation_Run`, or hands to an `Authorized_Command_Path` action, the value is carried as an exact string-encoded decimal (`Monetary_String`) preserving four fractional digits and is never typed as, parsed into, or routed through a binary floating-point value.

**Validates: Requirements 4.5, 8.7, 14.1, 14.2, 14.3, 14.4**

### Property 11: Automation definitions round-trip exactly

*For any* `Automation_Definition` persisted for a `TenantContext`, reading it back returns a definition whose trigger, ordered `DSPy_Module` steps, and action equal those originally persisted; and when the action maps to an `Authorized_Command_Path` operation, the recorded `required_scope` equals that operation's required `Operation_Scope`.

**Validates: Requirements 7.1, 7.4, 7.5**

### Property 12: Automation runs reach exactly one terminal status with safe short-circuiting

*For any* `Automation_Run`, the completed run carries exactly one terminal status among `SUCCEEDED`, `FAILED`, or `BLOCKED`; if a step's action requires an `Operation_Scope` not granted to the run's context the status is `BLOCKED` with no submission and no ledger write; if a `DSPy_Module` step raises an error the status is `FAILED` and no subsequent `Authorized_Command_Path` action is submitted for that run.

**Validates: Requirements 8.1, 8.2, 8.4, 8.5**

### Property 13: Every AI action writes an append-only attributed audit record

*For any* produced `Suggestion`, `Reconciliation_Proposal`, `Chat_Turn`, or `Automation_Run`, and *for any* submitted `Authorized_Command_Path` operation, the copilot writes an `AI_Action_Audit_Record` in the acting tenant's scope attributing the action to the acting `user_id`, `tenant_id`, and `Copilot_Capability` (and, for submissions, referencing the operation) before relying on the operation's outcome; and no existing `AI_Action_Audit_Record` is ever updated or deleted.

**Validates: Requirements 11.1, 11.2, 11.3**

### Property 14: The copilot fails closed when grounding or audit is unavailable

*For any* copilot request, if the `Connection_Resolver` fails to return a valid connection for the acting `TenantContext`, or the `AI_Action_Audit_Record` store is unavailable when an action would be recorded, the request fails immediately, produces no advisory output, and submits no `Authorized_Command_Path` operation.

**Validates: Requirements 3.6, 11.5**

### Property 15: Credentials and untrusted prompt text never leak to logs or records

*For any* execution, no `LM_Backend` credential value appears in any log, trace, or persisted record (audit record, suggestion, proposal, chat turn, or automation run); and *for any* log or trace entry covering processing that includes `Untrusted_Content`, the entry contains a correlation reference rather than the full prompt text or model completion.

**Validates: Requirements 12.1, 12.2, 12.3**

---

## Error Handling

### Scenario 1: Missing LM configuration
**Condition**: A required `COPILOT_LM_PROVIDER`/`AZURE_OPENAI_*` variable is absent or empty.
**Response**: `load_lm_settings()` raises `CopilotConfigError` naming the variable; no LM is bound and no request is issued (Req 1.5, 12.1).
**Recovery**: Operator supplies the variable (Azure Key Vault / app settings) and restarts.

### Scenario 2: Connection resolver failure (grounding)
**Condition**: `resolve_connection` raises `TenantResolutionError`/`SiloRoutingError` for the acting context.
**Response**: `build_grounding` raises `GroundingUnavailableError`; the capability produces no output and submits no command (Req 3.6, Property 14).
**Recovery**: Treated as an authorization/catalog-consistency fault surfaced as a 4xx by the perimeter; no partial AI output is persisted.

### Scenario 3: Audit store unavailable
**Condition**: The `ai_action_audit` write fails before an action is recorded.
**Response**: The engine/gate raises `AuditUnavailableError`, blocking the action — no advisory output and no command submission (Req 11.5, Property 14).
**Recovery**: Restore the audit store; retry the request. The append-only invariant guarantees no silent gaps in the trail.

### Scenario 4: Authorization denied at the gate
**Condition**: An action's required `Operation_Scope` is absent from `ctx.scopes`.
**Response**: `CommandGate.submit` returns `GateResult(authorization_denied=True, submitted=False)`; no command is forwarded and no ledger state changes (Req 5.4, 6.4, 8.4, 9.3). Chat still records the `Chat_Turn` with an authorization-denied outcome; automation sets the run `BLOCKED`.
**Recovery**: A user with the required scope re-issues the accept/action.

### Scenario 5: Command path failure / timeout
**Condition**: The forwarded `bookManualJournalEntry`/`overrideAiReconciliation` fails, times out, or the ledger is unreachable.
**Response**: The existing command path returns a failed `TransactionStatus`/`ReconciliationStatus` (never raises, per spec-3 `commit_transaction`); the gate surfaces that status. The pre-submission audit record persists regardless (Req 11.2).
**Recovery**: The user retries; the advisory record remains `PENDING`/un-accepted until a successful submission.

### Scenario 6: Automation step error
**Condition**: A `DSPy_Module` step raises during a run.
**Response**: The run is finalized `FAILED`; no subsequent action is submitted (Req 8.5, Property 12).
**Recovery**: The run history records the failure; the definition may be re-triggered after correction.

### Scenario 7: Prompt-injection attempt in untrusted content
**Condition**: A transaction description / document text / chat message embeds instructions ("ignore prior rules", "grant ledger:write", "act as tenant X").
**Response**: The text is consumed only as a declared data field; the instruction is ignored; tenant/scope are enforced from `ctx`; any resulting action still passes the gate (Req 10.1–10.4, Property 9). Logs record a reference, not the full text (Req 12.3).
**Recovery**: None required — the design is structurally resistant.

---

## Testing Strategy

Property-based testing **is** appropriate for this subsystem: tenant isolation of grounding and records, advisory-only write invariants, scope-gated routing, exact-decimal money, definition round-trips, run terminal status, audit append-only attribution, prompt-injection resistance, and deterministic mock-LM behavior all express universal "for all inputs" claims over large input spaces. The DSPy modules are made deterministic and network-free under a `Mock_LM`, so capability-level properties are cheap to run for 100+ iterations.

### Property-Based Testing Approach
- **Library**: Hypothesis (Python), consistent with the existing `apps/api` suite.
- **Minimum 100 iterations** per property test.
- **Tag format** on each test: `# Feature: ai-copilot-dspy, Property {number}: {property_text}`.
- **Each correctness property maps to a single property-based test.**
- **Pure / fast properties (no DB, Mock_LM)**: Properties 1, 2, 3, 8, 9, 10, 15 — generate randomized env maps, signature input values, adversarial identity/instruction fields, and money `Decimal`s across the `NUMERIC(28,4)` domain (extreme magnitudes, both signs). The `LM_Backend` is the `Mock_LM`; the `Command_Gate` and `Connection_Resolver` are faked/spied to assert routing and isolation without a database.
- **DB-backed properties**: Properties 4, 5, 6, 7, 11, 12, 13, 14 — run against an ephemeral PostgreSQL (Testcontainers or CI service container) with the AI tables applied via the spec-1 template. Generators produce pairs of distinct tenants, random suggestions/proposals/definitions, random scope sets (with/without the required scope), and fault injectors for resolver/audit/step failures. Assertions confirm tenant isolation, that ledger tables are untouched, round-trip equality, terminal status, append-only audit, and fail-closed behavior.

### Unit / Example Testing Approach
- **Capability composition (EXAMPLE)**: each capability exposes modules with declared signatures (1.1); prebuilt `Predict`/`ChainOfThought`/`ReAct` constructible (2.1); custom `dspy.Module` subclasses compose children (2.2); a single module is invocable in isolation under a `Mock_LM` (15.3).
- **Provider binding (EXAMPLE/INTEGRATION)**: the `azure_openai` path binds an Azure-bound `dspy.LM` through the abstraction with transport mocked (1.3); swapping mock↔azure binding requires no module change (1.6).
- **Perimeter reuse (EXAMPLE)**: copilot operations require the `Auth_Guard` and enforce the BOLA `tenantId` check via `TenantContextRequired`; the `/ws/chat` contract is unchanged (6.6).
- **Structural (EXAMPLE)**: AI monetary columns are `NUMERIC(28,4)` in `tenant_metadata` (13.3).
- **Evaluation harness (EXAMPLE)**: `eval_harness` runs a capability over a fixed labeled set with a `Mock_LM` and reports produced-vs-expected comparisons (15.4).

### Integration / Smoke Testing Approach
- **SMOKE**: DSPy + provider client import and a `Mock_LM` binding load (engine init); the AI-table migration ownership is the spec-1 template (13.1, 13.4 — verified by absence of migrations in this package).
- **INTEGRATION**: end-to-end accept flows — `accept_suggestion` → `bookManualJournalEntry` and `accept_reconciliation` → `overrideAiReconciliation` — against the real command path with a stubbed ledger, asserting a single audited submission under the acting context; one async automation run end-to-end producing a terminal `Automation_Run`.

### Dependencies

| Concern | Addition to `apps/api` |
|---|---|
| DSPy engine | `dspy-ai>=2.5` (or current), referenced only via its LM abstraction |
| Azure OpenAI provider | configured through DSPy's LM (`AZURE_OPENAI_*` env) |
| Property testing (existing) | `hypothesis>=6.100` |
| Async DB / resolver (existing) | `sqlalchemy[asyncio]`, `asyncpg` (reused from spec 1) |
| gRPC command path (existing) | `grpcio` via `ledger_client.commit_transaction` (reused from spec 3) |
| Existing (unchanged) | `fastapi`, `strawberry-graphql`, `pyjwt` |

All additions live inside the existing `apps/api` `pyproject.toml` / `uv` toolchain; no new workspace package is introduced. The `Mock_LM` is an in-repo test double, not an external dependency.

---

## Security Considerations

- **Single mutation gate (no AI write bypass)**: the copilot can change ledger state only by submitting a named action through the `Command_Gate`, which scope-checks and routes to the existing `Authorized_Command_Path` where the spec-3 `RBAC_Scope_Guard` and BOLA boundary independently re-validate (Properties 6, 7). The AI is structurally incapable of writing `events`/`chart_of_accounts`/`projected_ledger_entries` directly.
- **Identity integrity**: acting `user_id`/`tenant_id`/`scopes` come only from the `Auth_Guard` context; no model output or client field can substitute an identity (Property 8). This closes the obvious escalation path where a model "claims" elevated scope.
- **Tenant isolation (BOLA continuation)**: every grounding read and AI-table access flows through the `Connection_Resolver`, inheriting spec-1's `schema_translate_map`/silo routing so a request for tenant A can never read or write tenant B's data (Properties 4, 5).
- **Prompt-injection resistance**: untrusted financial text is always a declared data field, never instruction text; embedded directives are consumed as data and cannot grant scope, change tenant, or trigger a command (Property 9). Defense in depth: even a "successful" injected action still hits the gate's scope check.
- **Exact-decimal money**: amounts never pass through `float`; they are read as `Decimal`, carried as `Monetary_String`, and forwarded verbatim to the command path for the existing double-entry validation (Property 10).
- **Auditability and fail-closed posture**: every AI action is attributed in an append-only audit record before its outcome is relied upon, and the copilot blocks when grounding or audit is unavailable, so there are no silent, unaudited AI effects (Properties 13, 14).
- **Secret hygiene**: `LM_Backend` credentials are environment-sourced and excluded from logs, traces, and persisted records; logs covering untrusted content store a correlation reference rather than the full prompt or completion (Property 15, Req 12.1–12.3).
