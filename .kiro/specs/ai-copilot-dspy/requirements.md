# Requirements Document

## Introduction

This document specifies the requirements for the **AI Copilot (DSPy)** subsystem of the Unified FinOps Engine (codename "LedgerMind") — the fifth and final planned production spec, and the only net-new capability not present in the original PRD. It adds an AI copilot for **suggestions**, **conversational chat**, and **automation building** to the existing Python `apps/api` service (the tier the PRD §1.1 designates for "AI ingestion"), implemented with **DSPy** using both prebuilt modules (e.g. `Predict`, `ChainOfThought`, `ReAct`) and custom `Module` subclasses so that AI workflows are customizable and composable.

The copilot is **advisory and command-routed**: it never mutates the ledger or any read model directly. Every state-changing action it proposes flows through the existing authorized command path (`bookManualJournalEntry` / `overrideAiReconciliation`) delivered in spec 3, which already enforces RBAC scopes, the BOLA tenant boundary, double-entry validation, optimistic concurrency, and the append-only audit chain. This spec also implements the **AI reconciliation matching** logic that specs 2 and 3 explicitly deferred here, behind the same `overrideAiReconciliation` human-in-the-loop contract.

### Context from prior specs

- **`finops-platform-scaffold` (complete):** Turborepo monorepo. `apps/api` is a FastAPI inbound adapter owning the JWT/BOLA `Auth_Guard` (`get_tenant_context`) that decodes a bearer token into a `TenantContext{user_id, tenant_id, schema_name, scopes}`.
- **`data-persistence-foundation` (specced):** A `Global_Catalog` plus per-tenant storage. A `Connection_Resolver` maps a resolved `TenantContext` to a tenant-scoped async connection whose unqualified table names resolve only to that tenant's schema. The `Tenant_Schema_Template` is the migration mechanism that defines per-tenant tables (`events`, `chart_of_accounts`, `projected_ledger_entries`, `bridge_messages`). Money is `NUMERIC(28,4)` exact decimal, surfaced as Python `Decimal`.
- **`event-sourced-ledger-core` (specced):** The Rust `Ledger_Core` implements `CommitTransaction` (double-entry validation, optimistic concurrency, SHA-256 hash chain) and asynchronously projects events into `chart_of_accounts` and `projected_ledger_entries`. The AI reconciliation logic and the `overrideAiReconciliation` / `RECONCILIATION_OVERRIDE` behavior were deferred to **this** spec.
- **`api-graphql-and-realtime` (specced):** FastAPI `apps/api` exposes the real GraphQL surface with an `RBAC_Scope_Guard` (deny-by-default scope checks on top of the BOLA boundary), the `bookManualJournalEntry` mutation forwarding to the ledger over gRPC, the `overrideAiReconciliation` perimeter contract (validate + record/forward a `RECONCILIATION_OVERRIDE` command; AI matching deferred here), and a `Realtime_Hub` (`/ws/chat`) with Redis fan-out for human DM/bridge messaging.

This spec **consumes** those components; it does not modify the ledger domain, the core GraphQL/RBAC/realtime plumbing, or the database migration toolchain.

### Decisions confirmed during clarification

1. **LM backend.** The `LM_Backend` requirement targets **Azure OpenAI** in deployed environments but is written against DSPy's LM abstraction so the provider is swappable, and a deterministic fake/mock LM is injectable for tests.
2. **New per-tenant AI tables.** This spec **defines** the minimal AI-specific per-tenant tables (suggestions, reconciliation proposals, chat sessions/turns, automation definitions, automation runs, AI action audit) as logical structures and invariants, but **defers physical creation/migration to the `Tenant_Schema_Template`** mechanism owned by `data-persistence-foundation` (spec 1), mirroring how spec 3 treats the document registry as an assumed dependency.
3. **Automation execution.** Automations execute **asynchronously** in the background; each execution produces an `Automation_Run` record with a terminal status. Any ledger-affecting step still routes through the `Authorized_Command_Path`.
4. **Chat transport.** The Chat Copilot is served by **dedicated authenticated GraphQL/HTTP operations** (request/response with a persisted `Chat_Session`) that reuse the `Auth_Guard` and `RBAC_Scope_Guard`; streaming delivery MAY reuse the existing `Realtime_Hub`, but the existing `/ws/chat` human-messaging contract is unchanged.
5. **Grounding.** The `Grounding_Context` is built from **direct tenant-scoped SQL reads** via the spec-1 `Connection_Resolver` over `chart_of_accounts`, `projected_ledger_entries`, and `events`. A vector/semantic store is out of scope for this spec.

### Non-Goals (deferred to or owned by other specs)

- **Ledger domain internals** — double-entry math, event append, hash chain, projection — owned by `event-sourced-ledger-core` (spec 2). This spec only constructs commands and submits them through the existing command path.
- **The core GraphQL/RBAC/realtime plumbing** — owned by `api-graphql-and-realtime` (spec 3). This spec reuses the `Auth_Guard`, `RBAC_Scope_Guard`, `gRPC_Client`, command mutations, and `Realtime_Hub` unchanged.
- **Physical creation and migration of the new AI tables** — the logical definitions are specified here, but their migrations are owned by `data-persistence-foundation` (spec 1) via the `Tenant_Schema_Template`.
- **The web/UI rendering of the copilot** — owned by `web-application` (spec 4). This spec defines the API/engine contracts the UI consumes, not React components.
- **Vector store / embedding infrastructure**, model fine-tuning, and model hosting/provisioning — infrastructure, not application logic.

## Glossary

- **Copilot_Engine**: The DSPy-based AI subsystem added to `apps/api` by this spec, responsible for configuring the `LM_Backend`, composing `DSPy_Module`s, building the `Grounding_Context`, and producing advisory outputs (suggestions, reconciliation proposals, chat answers, automation steps).
- **LM_Backend**: The configurable language model interface used by DSPy. In deployed environments it is backed by Azure OpenAI; in tests it is replaced by a `Mock_LM`. The `Copilot_Engine` references the `LM_Backend` only through DSPy's LM abstraction.
- **Mock_LM**: A deterministic, network-free `LM_Backend` implementation injected during tests so that `DSPy_Module` behavior is reproducible without external model calls.
- **DSPy_Signature**: A typed declaration of a DSPy step's input and output fields used by the `Copilot_Engine` to define what a step consumes and produces.
- **DSPy_Module**: A composable DSPy unit — a prebuilt module (`Predict`, `ChainOfThought`, `ReAct`) or a custom `dspy.Module` subclass — that the `Copilot_Engine` invokes to perform an AI step.
- **Copilot_Capability**: A named copilot function realized by one or more composed `DSPy_Module`s: `SUGGESTION`, `RECONCILIATION`, `CHAT`, or `AUTOMATION_STEP`.
- **TenantContext**: The decoded authorization context `{user_id, tenant_id, schema_name, scopes}` produced by the existing `Auth_Guard`. Reused unchanged.
- **Auth_Guard**: The existing scaffold dependency that decodes/validates a JWT, enforces the BOLA tenant boundary, and produces a `TenantContext`. Reused unchanged.
- **RBAC_Scope_Guard**: The existing spec-3 deny-by-default authorization layer that requires an operation's declared `Operation_Scope`s to be present in `TenantContext.scopes`. Reused unchanged.
- **Operation_Scope**: A named permission string from `tenant_assignments.granted_scopes` surfaced in `TenantContext.scopes` (for example `ledger:read`, `ledger:write`, `invoice:approve`).
- **Connection_Resolver**: The spec-1 component that maps a resolved `TenantContext` to a tenant-scoped async database connection whose unqualified table names resolve only to that tenant's schema.
- **Grounding_Context**: The structured, read-only snapshot of a tenant's financial data (drawn from `chart_of_accounts`, `projected_ledger_entries`, and `events`) assembled exclusively through the `Connection_Resolver` for a single `TenantContext` and supplied as input to a `DSPy_Module`.
- **Authorized_Command_Path**: The existing spec-3 mutation path — `bookManualJournalEntry` (forwarding `BOOK_JOURNAL_ENTRY` to the `Ledger_Core` over gRPC) and `overrideAiReconciliation` (recording/forwarding a `RECONCILIATION_OVERRIDE` command) — that enforces RBAC, tenant isolation, double-entry, optimistic concurrency, and append-only audit. The sole route by which copilot output may cause a state change.
- **Suggestion**: An advisory `Copilot_Engine` output (for example a transaction categorization, a proposed journal entry, an account mapping, or an anomaly flag) that is recorded for human review and never directly applied to the ledger.
- **Reconciliation_Proposal**: An advisory `Copilot_Engine` output proposing a match between a bank transaction and a system entity, recorded for human review; a human's acceptance is enacted only through `overrideAiReconciliation`.
- **Scope_Gated_Action**: A copilot-initiated action whose execution the `Copilot_Engine` permits only when the required `Operation_Scope`s are present in the acting `TenantContext.scopes`.
- **Chat_Session**: A persisted, tenant-scoped conversational thread between a user and the Chat Copilot, composed of ordered `Chat_Turn`s.
- **Chat_Turn**: One ordered user-message-and-copilot-answer exchange within a `Chat_Session`.
- **Automation_Definition**: A persisted, per-tenant definition of an automation as an ordered composition of a trigger, one or more `DSPy_Module` steps, and an action, created and owned by a tenant.
- **Automation_Run**: A persisted record of a single execution of an `Automation_Definition`, carrying a terminal status (`SUCCEEDED`, `FAILED`, or `BLOCKED`) and references to any actions taken.
- **AI_Action_Audit_Record**: A persisted, append-only record attributing a copilot-initiated action (suggestion creation, proposal creation, command submission, automation run) to its acting `user_id`, `tenant_id`, capability, and `LM_Backend` invocation, for traceability.
- **Monetary_String**: An exact, string-encoded decimal monetary value (for example `"1200.0000"`), never an IEEE-754 binary floating-point value, matching the boundary convention of spec 3 and the `NUMERIC(28,4)` storage of spec 1.
- **Untrusted_Content**: Tenant-supplied or document-derived free text (for example transaction descriptions, uploaded financial document text, or chat input) that may contain embedded instructions and is therefore treated as data, never as instructions to the `Copilot_Engine`.
- **AI_Table_Set**: The minimal set of per-tenant tables this spec defines logically and whose physical creation is deferred to the spec-1 `Tenant_Schema_Template`: suggestion records, reconciliation proposal records, chat sessions and turns, automation definitions, automation runs, and AI action audit records.

## Requirements

### Requirement 1: DSPy Workflow Engine and Configurable LM Backend

**User Story:** As an AI platform engineer, I want a DSPy-based engine with a configurable, swappable language model backend, so that copilot capabilities are built from composable DSPy modules and can run against Azure OpenAI in production and a deterministic mock in tests.

#### Acceptance Criteria

1. THE Copilot_Engine SHALL define each Copilot_Capability as one or more composed DSPy_Module instances, each governed by a DSPy_Signature that declares the step's typed input fields and output fields.
2. THE Copilot_Engine SHALL configure the LM_Backend through DSPy's language model abstraction and SHALL read the LM_Backend connection parameters from environment variables, containing no hardcoded model credential literal in source.
3. WHEN the Copilot_Engine is configured for a deployed environment, THE Copilot_Engine SHALL bind the LM_Backend to Azure OpenAI through the DSPy LM abstraction.
4. WHEN the Copilot_Engine is configured for a test environment, THE Copilot_Engine SHALL bind the LM_Backend to a Mock_LM and SHALL invoke no external model endpoint.
5. IF a required LM_Backend configuration environment variable is absent or empty when the Copilot_Engine initializes, THEN THE Copilot_Engine SHALL raise a configuration error naming the missing variable and SHALL NOT issue any LM_Backend request.
6. THE Copilot_Engine SHALL reference the LM_Backend only through the DSPy LM abstraction, so that substituting the Azure OpenAI binding for a Mock_LM requires no change to any DSPy_Module or Copilot_Capability definition.

### Requirement 2: Composable Prebuilt and Custom DSPy Modules

**User Story:** As an AI platform engineer, I want copilot workflows assembled from both prebuilt and custom DSPy modules, so that I can customize AI workflows from reusable components per the PRD's net-new requirement.

#### Acceptance Criteria

1. THE Copilot_Engine SHALL support composing Copilot_Capabilities from prebuilt DSPy_Module types including `Predict`, `ChainOfThought`, and `ReAct`.
2. THE Copilot_Engine SHALL support composing Copilot_Capabilities from custom DSPy_Module types defined as `dspy.Module` subclasses that invoke other DSPy_Module instances internally.
3. WHEN a custom DSPy_Module composes one or more child DSPy_Module instances, THE Copilot_Engine SHALL invoke the composed module such that its declared DSPy_Signature output fields are produced from its declared input fields.
4. WHEN the Copilot_Engine executes a DSPy_Module, THE Copilot_Engine SHALL provide every input field declared by that module's DSPy_Signature and SHALL return an output object carrying every output field declared by that DSPy_Signature.
5. WHERE a DSPy_Module is invoked with a Mock_LM under a fixed configuration and fixed input field values, THE Copilot_Engine SHALL produce the same declared output field values on repeated invocations, so that module behavior is deterministic in tests.

### Requirement 3: Tenant-Scoped Grounding

**User Story:** As a security engineer, I want every copilot input grounded only in the requesting tenant's data through the existing connection resolver, so that no cross-tenant data ever enters a prompt or an output.

#### Acceptance Criteria

1. WHEN the Copilot_Engine assembles a Grounding_Context for a TenantContext, THE Copilot_Engine SHALL read the supporting financial data from `chart_of_accounts`, `projected_ledger_entries`, and `events` through a connection obtained from the Connection_Resolver for that TenantContext.
2. WHEN the Copilot_Engine assembles a Grounding_Context for a TenantContext, THE Copilot_Engine SHALL include only rows resident in that tenant's schema and SHALL exclude rows from any other tenant's schema.
3. WHEN the Copilot_Engine supplies input to a DSPy_Module, THE Copilot_Engine SHALL populate that input solely from the Grounding_Context assembled for the acting TenantContext and from the acting user's request, and SHALL NOT include data resolved for any other tenant.
4. THE Copilot_Engine SHALL obtain all tenant financial data exclusively through the Connection_Resolver for the acting TenantContext and SHALL NOT issue a database read using a schema or connection derived from any client-supplied value other than the validated TenantContext.
5. WHEN the Copilot_Engine returns an output for a TenantContext, THE Copilot_Engine SHALL persist and return that output only within the acting tenant's scope and SHALL NOT expose it to any other tenant.
6. IF the Connection_Resolver fails to return a valid connection for the acting TenantContext, THEN THE Copilot_Engine SHALL fail the copilot request immediately, SHALL produce no advisory output, and SHALL submit no Authorized_Command_Path operation for that request.

### Requirement 4: Advisory-Only Suggestions

**User Story:** As a finance manager, I want AI-generated financial suggestions grounded in my data, so that I can review categorizations, proposed journal entries, account mappings, and anomaly flags before a human applies any of them.

#### Acceptance Criteria

1. WHEN the Copilot_Engine produces a Suggestion for an authorized TenantContext, THE Copilot_Engine SHALL derive that Suggestion from the Grounding_Context assembled for that TenantContext.
2. WHEN the Copilot_Engine produces a Suggestion, THE Copilot_Engine SHALL persist the Suggestion within the acting tenant's scope as an advisory record and SHALL NOT write to `events`, `chart_of_accounts`, or `projected_ledger_entries`.
3. THE Copilot_Engine SHALL limit a Suggestion to an advisory record and SHALL NOT submit any Authorized_Command_Path command as a direct effect of producing a Suggestion.
4. WHEN a human accepts a Suggestion that proposes a journal entry, THE Copilot_Engine SHALL enact that acceptance only by submitting a `bookManualJournalEntry` operation through the Authorized_Command_Path under the accepting user's TenantContext.
5. WHEN a Suggestion proposes a monetary amount, THE Copilot_Engine SHALL represent that amount as a Monetary_String and SHALL NOT convert it through a binary floating-point representation.
6. WHEN reading the suggestions of an authorized TenantContext, THE Copilot_Engine SHALL return only Suggestions resident in that tenant's scope and SHALL NOT return Suggestions belonging to any other tenant.

### Requirement 5: AI Reconciliation Matching with Human-in-the-Loop Override

**User Story:** As a finance manager, I want the copilot to propose matches between bank transactions and system entities, so that I can accept or reject each proposed match through the existing override contract while the AI never reconciles autonomously.

#### Acceptance Criteria

1. WHEN the Copilot_Engine evaluates reconciliation for an authorized TenantContext, THE Copilot_Engine SHALL produce a Reconciliation_Proposal pairing a bank transaction with a candidate matched system entity, derived from the Grounding_Context assembled for that TenantContext.
2. WHEN the Copilot_Engine produces a Reconciliation_Proposal, THE Copilot_Engine SHALL persist the proposal within the acting tenant's scope as an advisory record and SHALL NOT mark any bank transaction as reconciled and SHALL NOT write to `events`, `chart_of_accounts`, or `projected_ledger_entries`.
3. WHEN a human accepts a Reconciliation_Proposal, THE Copilot_Engine SHALL evaluate the `invoice:approve` Operation_Scope against the accepting user's TenantContext before any submission, and SHALL enact an accepted proposal only by submitting an `overrideAiReconciliation` operation through the Authorized_Command_Path carrying the proposal's `bankTransactionId`, the `matchedSystemEntityId`, and an `overrideReason`, under the accepting user's TenantContext.
4. IF the acting TenantContext lacks the `invoice:approve` Operation_Scope, THEN THE Copilot_Engine SHALL deny the acceptance before submission, SHALL NOT submit the `overrideAiReconciliation` operation, and SHALL NOT record the proposed match as reconciled.
5. WHEN a human rejects a Reconciliation_Proposal, THE Copilot_Engine SHALL record the rejection within the acting tenant's scope and SHALL NOT submit any Authorized_Command_Path command for that proposal.
6. THE Copilot_Engine SHALL limit its reconciliation behavior to producing, persisting, and routing proposals through the Authorized_Command_Path and SHALL NOT directly perform the reconciliation state change in any tenant's storage.

### Requirement 6: Chat Copilot

**User Story:** As a finance manager, I want a conversational assistant that answers questions about my tenant's financial data and can offer guided actions, so that I can explore my books and take authorized actions in a single thread.

#### Acceptance Criteria

1. WHEN an authorized user submits a chat message for a TenantContext, THE Copilot_Engine SHALL produce an answer derived from the Grounding_Context assembled for that TenantContext and SHALL persist the exchange as a Chat_Turn within a Chat_Session resident in that tenant's scope.
2. WHEN the Copilot_Engine answers a chat message, THE Copilot_Engine SHALL base the answer only on the acting tenant's Grounding_Context and SHALL NOT include data resolved for any other tenant.
3. WHEN a chat exchange proposes a state-changing action, THE Copilot_Engine SHALL enact that action only by submitting the corresponding Authorized_Command_Path operation under the acting user's TenantContext, and SHALL otherwise return the answer as advisory text.
4. IF the acting TenantContext lacks an Operation_Scope required by a chat-proposed action, THEN THE Copilot_Engine SHALL decline to submit that action and SHALL return an authorization-denied result for the action while still recording the Chat_Turn.
5. WHEN the Copilot_Engine retrieves a Chat_Session for an authorized TenantContext, THE Copilot_Engine SHALL return only Chat_Sessions resident in that tenant's scope and SHALL NOT return a Chat_Session belonging to any other tenant.
6. THE Copilot_Engine SHALL serve chat through an authenticated GraphQL or HTTP operation that resolves the acting TenantContext through the Auth_Guard, reusing the existing authentication and authorization layers without modifying the existing `/ws/chat` human-messaging contract.

### Requirement 7: Automation Definition Persistence

**User Story:** As a finance manager, I want to define automations composed of a trigger, AI steps, and an action, so that I can persist reusable workflows scoped to my tenant.

#### Acceptance Criteria

1. WHEN an authorized user creates an Automation_Definition for a TenantContext, THE Copilot_Engine SHALL persist the definition — its trigger, its ordered DSPy_Module steps, and its action — within that tenant's scope through a connection obtained from the Connection_Resolver.
2. WHEN the Copilot_Engine persists an Automation_Definition, THE Copilot_Engine SHALL record the definition only in the acting tenant's scope and SHALL NOT make it readable or executable by any other tenant.
3. WHEN an authorized user lists Automation_Definitions for a TenantContext, THE Copilot_Engine SHALL return only definitions resident in that tenant's scope.
4. IF an Automation_Definition references an action that maps to an Authorized_Command_Path operation, THEN THE Copilot_Engine SHALL record the Operation_Scope required by that action as part of the definition, so that scope enforcement is determinable before execution.
5. WHEN the Copilot_Engine reads back a persisted Automation_Definition, THE Copilot_Engine SHALL return a definition whose trigger, ordered steps, and action equal those originally persisted (persist-then-read round-trip equality).

### Requirement 8: Safe Asynchronous Automation Execution

**User Story:** As a finance manager, I want my automations to run in the background and record each execution, so that triggered workflows take only authorized actions and leave an auditable run history.

#### Acceptance Criteria

1. WHEN an Automation_Definition's trigger fires, THE Copilot_Engine SHALL execute the definition's ordered DSPy_Module steps asynchronously and SHALL create an Automation_Run record within the owning tenant's scope.
2. WHEN an Automation_Run completes, THE Copilot_Engine SHALL set the run's status to exactly one terminal value among `SUCCEEDED`, `FAILED`, or `BLOCKED`.
3. WHEN an Automation_Run reaches a step that maps to an Authorized_Command_Path operation, THE Copilot_Engine SHALL enact that step only by submitting the corresponding operation through the Authorized_Command_Path under the owning tenant's authorization context.
4. IF an Automation_Run's action requires an Operation_Scope that is not granted to the run's authorization context, THEN THE Copilot_Engine SHALL set the run's status to `BLOCKED`, SHALL NOT submit the action, and SHALL NOT write to `events`, `chart_of_accounts`, or `projected_ledger_entries`.
5. IF a DSPy_Module step within an Automation_Run raises an error, THEN THE Copilot_Engine SHALL set the run's status to `FAILED` and SHALL NOT submit any subsequent Authorized_Command_Path action for that run.
6. WHEN an Automation_Run executes, THE Copilot_Engine SHALL read tenant data only through the Connection_Resolver for the owning tenant and SHALL NOT access another tenant's storage.
7. WHEN any monetary amount is carried into an Authorized_Command_Path action during an Automation_Run, THE Copilot_Engine SHALL pass that amount as a Monetary_String and SHALL NOT convert it through a binary floating-point representation.

### Requirement 9: Scope-Gated AI Actions and Command-Path Routing

**User Story:** As a security engineer, I want every copilot-initiated state change gated by RBAC scopes and routed only through the authorized command path, so that the AI can never bypass authorization or accounting rules.

#### Acceptance Criteria

1. THE Copilot_Engine SHALL cause a change to `events`, `chart_of_accounts`, or `projected_ledger_entries` only by submitting an Authorized_Command_Path operation and SHALL NOT write to those tables directly under any capability.
2. WHEN the Copilot_Engine submits a Scope_Gated_Action, THE Copilot_Engine SHALL submit it through the Authorized_Command_Path so that the existing RBAC_Scope_Guard and BOLA tenant boundary evaluate the action before any state change occurs.
3. IF the acting TenantContext lacks an Operation_Scope required by a Scope_Gated_Action, THEN THE Copilot_Engine SHALL deny the action, SHALL NOT submit the corresponding Authorized_Command_Path operation, and SHALL produce no ledger state change.
4. WHEN the Copilot_Engine submits a `bookManualJournalEntry` action, THE Copilot_Engine SHALL require the `ledger:write` Operation_Scope to be present in the acting TenantContext before submission.
5. WHEN the Copilot_Engine submits an `overrideAiReconciliation` action, THE Copilot_Engine SHALL require the `invoice:approve` Operation_Scope to be present in the acting TenantContext before submission.
6. THE Copilot_Engine SHALL derive the acting identity and scopes for any submitted action solely from the TenantContext produced by the Auth_Guard and SHALL NOT derive them from any model-generated or client-supplied identity field.

### Requirement 10: Prompt-Injection Resistance for Untrusted Content

**User Story:** As a security engineer, I want untrusted financial text treated as data rather than instructions, so that a malicious transaction description or document cannot make the copilot act outside its authorization.

#### Acceptance Criteria

1. WHEN the Copilot_Engine includes Untrusted_Content in a DSPy_Module input, THE Copilot_Engine SHALL supply that content only as a declared data input field of the DSPy_Signature and SHALL NOT merge it into the instruction portion of the module.
2. IF Untrusted_Content contains text that purports to instruct the Copilot_Engine to change tenant scope, escalate privileges, or bypass the Authorized_Command_Path, THEN THE Copilot_Engine SHALL disregard that embedded instruction and SHALL continue to enforce the acting TenantContext and scope checks.
3. WHEN the Copilot_Engine produces an action proposal influenced by Untrusted_Content, THE Copilot_Engine SHALL still subject that action to the Scope_Gated_Action checks of Requirement 9 before any submission.
4. THE Copilot_Engine SHALL NOT grant an Operation_Scope, alter the acting tenant_id, or submit an Authorized_Command_Path operation as a result of content appearing within an Untrusted_Content field.

### Requirement 11: Auditability of AI-Initiated Actions

**User Story:** As an auditor, I want every AI-initiated action attributed and recorded, so that I can trace which user, tenant, and capability produced each suggestion, proposal, and submitted command.

#### Acceptance Criteria

1. WHEN the Copilot_Engine produces a Suggestion, a Reconciliation_Proposal, a Chat_Turn, or an Automation_Run, THE Copilot_Engine SHALL write an AI_Action_Audit_Record within the acting tenant's scope attributing the action to the acting `user_id`, the `tenant_id`, and the Copilot_Capability.
2. WHEN the Copilot_Engine submits an Authorized_Command_Path operation, THE Copilot_Engine SHALL record an AI_Action_Audit_Record referencing the submitted operation and the acting `user_id` before relying on the operation's outcome.
3. THE Copilot_Engine SHALL treat AI_Action_Audit_Records as append-only and SHALL NOT update or delete an existing AI_Action_Audit_Record.
4. WHEN the Copilot_Engine writes an AI_Action_Audit_Record, THE Copilot_Engine SHALL record it only in the acting tenant's scope and SHALL NOT expose it to any other tenant.
5. IF the AI_Action_Audit_Record store is unavailable when an AI action would be recorded, THEN THE Copilot_Engine SHALL block the AI action, SHALL produce no advisory output, and SHALL submit no Authorized_Command_Path operation until the audit store is available.

### Requirement 12: Sensitive Data Handling

**User Story:** As a privacy officer, I want secrets and personal data kept out of logs and prompts, so that the copilot does not leak credentials or unnecessary personal data through the language model or the audit trail.

#### Acceptance Criteria

1. THE Copilot_Engine SHALL read the LM_Backend credentials from environment variables and SHALL NOT write an LM_Backend credential value to any log, trace, or persisted record.
2. WHEN the Copilot_Engine records an AI_Action_Audit_Record or persists a Suggestion, Reconciliation_Proposal, Chat_Turn, or Automation_Run, THE Copilot_Engine SHALL NOT include an LM_Backend credential value in the persisted content.
3. WHEN the Copilot_Engine emits a log or trace entry for processing that contains any Untrusted_Content, THE Copilot_Engine SHALL NOT include the full prompt text or model completion in that entry, recording instead a reference sufficient for correlation.
4. WHERE a log or trace entry contains no Untrusted_Content, THE Copilot_Engine MAY include the full prompt text and model completion for that entry.

### Requirement 13: Minimal AI Table Definitions Deferred to the Tenant Schema Template

**User Story:** As a backend engineer, I want the copilot's new per-tenant tables defined logically here but created through the existing schema-template mechanism, so that the data layer stays the single owner of migrations.

#### Acceptance Criteria

1. THE AI_Copilot spec SHALL define the logical structure and tenant-scoping invariants of the AI_Table_Set (suggestion records, reconciliation proposal records, chat sessions, chat turns, automation definitions, automation runs, and AI action audit records) without authoring their physical migrations.
2. THE Copilot_Engine SHALL access every table in the AI_Table_Set through a connection obtained from the Connection_Resolver for the acting TenantContext, and SHALL ensure every AI table access resolves within the acting tenant's schema and no other tenant's schema regardless of connection source.
3. WHERE a table in the AI_Table_Set stores a monetary value, THE AI_Copilot spec SHALL define that column as an exact-decimal `NUMERIC(28,4)` column consistent with the spec-1 Money_Column convention and SHALL NOT define it as a binary floating-point column.
4. THE AI_Copilot spec SHALL designate the physical creation and migration of the AI_Table_Set as an assumed dependency owned by the `Tenant_Schema_Template` of `data-persistence-foundation` and SHALL NOT create or alter database schemas itself.

### Requirement 14: Exact-Decimal Money in Proposed Amounts

**User Story:** As a finance manager, I want every monetary value the AI proposes to be exact, so that the copilot never introduces floating-point drift into amounts handed to the ledger.

#### Acceptance Criteria

1. THE Copilot_Engine SHALL represent every monetary amount it proposes in a Suggestion, a Reconciliation_Proposal, or an Automation_Run as a Monetary_String and SHALL NOT type any such amount as a binary floating-point value.
2. WHEN a chat answer carries a monetary amount into an Authorized_Command_Path action, THE Copilot_Engine SHALL represent that amount as a Monetary_String; a purely informational monetary figure rendered in chat answer text is not required to be a Monetary_String.
3. WHEN the Copilot_Engine reads a `NUMERIC(28,4)` monetary value from tenant storage into a Grounding_Context, THE Copilot_Engine SHALL preserve the value exactly with four fractional digits and SHALL NOT route it through a binary floating-point representation.
4. WHEN the Copilot_Engine hands a proposed monetary amount to an Authorized_Command_Path operation, THE Copilot_Engine SHALL transmit the value as its exact string-encoded decimal form for validation by the existing command path and SHALL NOT parse it into a binary floating-point value.

### Requirement 15: Deterministic, Mockable Behavior for Testing

**User Story:** As a test engineer, I want copilot workflows runnable against a mock LM with deterministic results, so that I can unit-test DSPy modules and evaluate capabilities without external model calls.

#### Acceptance Criteria

1. WHEN the Copilot_Engine runs under a test configuration, THE Copilot_Engine SHALL bind the LM_Backend to a Mock_LM and SHALL complete every Copilot_Capability without issuing an external model request.
2. WHERE a Copilot_Capability is executed with a Mock_LM under fixed configuration, fixed Grounding_Context, and fixed request input, THE Copilot_Engine SHALL produce the same advisory output on repeated executions.
3. THE Copilot_Engine SHALL expose each DSPy_Module such that it can be invoked in isolation with supplied input fields and a Mock_LM, so that a single module's output can be asserted in a unit test.
4. THE Copilot_Engine SHALL support an evaluation harness that runs a Copilot_Capability over a fixed set of labeled examples with a Mock_LM and reports a comparison of produced outputs against expected outputs.
