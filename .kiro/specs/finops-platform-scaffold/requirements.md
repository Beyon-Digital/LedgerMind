# Requirements Document

## Introduction

This document specifies the requirements for the **FinOps Platform Scaffold** of the Unified FinOps Engine — a polyglot, multi-tenant financial SaaS platform targeting Microsoft Azure. The scope is strictly the **scaffold**: a runnable, contract-faithful skeleton, not the full feature set.

The scaffold establishes four pillars derived from the approved design (`design.md`) and the authoritative source documents (`docs/prd.md`, `docs/ui-spec.md`):

1. A Turborepo + NPM-workspace monorepo orchestrating four applications and two shared packages across heterogeneous toolchains (Node, Python/`uv`, Rust/`cargo`).
2. A Next.js frontend foundation styled to the Stripe-like UI spec tokens, providing a dashboard shell and a reusable high-density data table.
3. A FastAPI inbound adapter exposing JWT-decoding/tenant-context middleware (the BOLA boundary), a stub GraphQL endpoint, and a WebSocket chat router.
4. A Rust core ledger exposing a `tonic` gRPC server matching the PRD's `ledger.proto` with a deterministic dummy `CommitTransaction` response.

Each service is a stub that exercises real wire protocols (GraphQL, gRPC, WebSocket, JWT) so later phases can replace dummy handlers with domain logic without re-plumbing. Requirements favor structural correctness and contract fidelity over business logic.

## Glossary

- **Monorepo_Workspace**: The Turborepo + NPM-workspace root that declares `apps/*` and `packages/*` as workspace members and orchestrates pipeline tasks (`build`, `dev`, `lint`, `test`).
- **Web_App**: The `apps/web` Next.js 14 App Router application providing the user-facing dashboard shell and tables.
- **Dashboard_Layout**: The `DashboardLayout` React component that renders the fixed 240px sidebar, top navigation, and a fluid content region.
- **Data_Table**: The reusable, high-density `DataTable` React component built on `@tanstack/react-table` with sticky headers and row selection.
- **API_Adapter**: The `apps/api` FastAPI inbound adapter (the Python perimeter port).
- **Auth_Guard**: The `get_tenant_context` dependency in `API_Adapter` that decodes the JWT and resolves a `TenantContext`.
- **TenantContext**: The decoded, validated authorization context containing `user_id`, `tenant_id`, `schema_name`, and `scopes`.
- **GraphQL_Endpoint**: The stub GraphQL `Query`/`Mutation` surface served by `API_Adapter` at `POST /graphql`, mirroring PRD §3.1.
- **WS_Chat_Router**: The WebSocket chat router mounted at `/ws/chat` in `API_Adapter` that validates and routes `ChatEnvelope` messages.
- **ChatEnvelope**: The JSON message wrapper containing `action`, `scope`, `authentication_token`, `routing`, and `payload`.
- **Ledger_Core**: The `apps/ledger` Rust application hosting the `tonic` gRPC server implementing `CoreLedgerEngine`.
- **Core_Ledger_Engine**: The gRPC service defined in `ledger.proto` exposing `CommitTransaction` and `RebuildProjections`.
- **Shared_UI_Package**: The `packages/ui` shared React component library (Shadcn-derived primitives plus `Data_Table`).
- **Shared_Config_Package**: The `packages/config` shared tooling configuration (ESLint, TSConfig base, Prettier).
- **Design_Tokens**: The Stripe-like visual tokens from `docs/ui-spec.md` (Inter/JetBrains Mono fonts, `tabular-nums`, color palette, 1px borders).
- **BOLA**: Broken Object Level Authorization — the security flaw the perimeter tenant-context check defends against.
- **Selection_Bar**: The floating action bar shown when one or more `Data_Table` rows are selected.

## Requirements

### Requirement 1: Monorepo Workspace Orchestration

**User Story:** As a platform engineer, I want a Turborepo + NPM-workspace monorepo that ties together all applications and shared packages, so that I can build, lint, and run the polyglot system through a single orchestrated task graph.

#### Acceptance Criteria

1. THE Monorepo_Workspace SHALL declare `apps/web`, `apps/api`, `apps/ledger`, `packages/ui`, and `packages/config` as workspace members.
2. THE Monorepo_Workspace SHALL define `build`, `dev`, `lint`, and `test` pipeline tasks in the Turbo task configuration.
3. THE Monorepo_Workspace SHALL declare the `build` task with a topological dependency on upstream workspace builds (`^build`).
4. WHEN the Turbo `build` task is invoked and every declared workspace member's own `build` task exits with code 0, THE Monorepo_Workspace SHALL terminate the `build` task with exit code 0.
5. IF any workspace member's `build` task exits with a non-zero code during the Turbo `build` task, THEN THE Monorepo_Workspace SHALL terminate the `build` task with a non-zero exit code and SHALL NOT start any task that declares a dependency on the failed member's `build` task.
6. WHERE a workspace member uses a non-Node toolchain, THE Monorepo_Workspace SHALL bridge it through a `package.json` script shim that invokes the native toolchain command (`uv run` for `API_Adapter`, `cargo run` for `Ledger_Core`).

### Requirement 2: Frontend Foundation and Design Tokens

**User Story:** As a frontend developer, I want a Next.js application configured with Tailwind and Shadcn styled to the UI spec tokens, so that all screens share the Stripe-like visual language.

#### Acceptance Criteria

1. THE Web_App SHALL be a Next.js 14 App Router application configured with TypeScript and Tailwind CSS, exposing `build`, `dev`, `lint`, and `test` scripts that each complete with a zero exit code on a clean checkout.
2. THE Web_App SHALL define the Design_Tokens color palette as Tailwind theme tokens with exactly these named values: `bg` = `#F7F9FC`, `surface` = `#FFFFFF`, `ink` = `#1A1F36`, `muted` = `#4F566B`, `accent` = `#635BFF`, and `border` = `#E3E8EE`, such that each named token resolves to its specified hex value and no listed token is absent.
3. THE Web_App SHALL register Inter as the sans-serif font family token and JetBrains Mono as the monospace font family token, such that the resolved sans-serif token lists Inter as its first family and the resolved monospace token lists JetBrains Mono as its first family.
4. WHEN the Web_App renders a numeric financial figure (an amount, balance, debit, or credit value) inside a Data_Table cell, THE Web_App SHALL apply the `tabular-nums` font-variant-numeric value to that cell's computed style.
5. THE Web_App SHALL import and render at least one Shadcn-derived primitive from the Shared_UI_Package rather than from a local duplicate of that primitive.
6. THE Web_App SHALL derive its TypeScript, ESLint, and Prettier configuration from the Shared_Config_Package baseline via `extends`/`import`, such that the Web_App declares no standalone ESLint or TSConfig rule set that omits the shared baseline.

### Requirement 3: Dashboard Shell Layout

**User Story:** As a user, I want a consistent dashboard shell with a sidebar and top navigation, so that I have a stable frame around every authenticated page.

#### Acceptance Criteria

1. WHEN the Dashboard_Layout renders, THE Web_App SHALL display a left sidebar anchored to the left viewport edge at a constant 240px width, a top navigation region anchored to the top viewport edge, and a main content region occupying the remaining horizontal space to the right of the sidebar.
2. WHEN the Dashboard_Layout receives child content, THE Web_App SHALL render that content exclusively within the main content region and SHALL NOT render it within the sidebar or the top navigation region.
3. THE Web_App SHALL render the Dashboard_Layout sidebar at a constant 240px width regardless of the content rendered in the main content region and regardless of the main content region's width.
4. WHEN the viewport width changes, THE Web_App SHALL set the main content region width to the viewport width minus the 240px sidebar width while keeping the sidebar width unchanged at 240px.
5. WHILE the main content region content exceeds the viewport height, THE Web_App SHALL keep the sidebar and the top navigation region fixed in position so that both remain fully visible as the main content region scrolls.
6. WHEN the Dashboard_Layout renders with no child content, THE Web_App SHALL still display the sidebar at 240px width and the top navigation region.

### Requirement 4: High-Density Data Table

**User Story:** As a finance manager, I want a reusable high-density ledger table with sticky headers and row selection, so that I can review and act on large sets of ledger rows efficiently.

#### Acceptance Criteria

1. THE Data_Table SHALL be implemented using `@tanstack/react-table` and SHALL accept a `columns` definition input and a `data` array input.
2. WHEN the Data_Table renders a `data` array containing N elements (where N is an integer greater than or equal to 0), THE Web_App SHALL render exactly N body rows and exactly one header row, such that an empty `data` array (N = 0) produces one header row and zero body rows.
3. WHERE `stickyHeader` is enabled, THE Data_Table SHALL render the header row pinned to the top edge of the scroll region so that the header row remains visible while the body rows are scrolled vertically.
4. WHILE rendering rows, THE Data_Table SHALL leave every element of the input `data` array unmutated and SHALL render from a separately derived row model.
5. WHERE row selection is enabled, WHILE the count of selected rows is greater than zero, THE Web_App SHALL display the Selection_Bar.
6. WHERE row selection is enabled, WHILE the count of selected rows equals zero, THE Web_App SHALL NOT display the Selection_Bar.
7. WHERE row selection is enabled, THE Data_Table SHALL report a selected-row count equal to the number of currently checked row checkboxes.

### Requirement 5: JWT Decoding and Tenant-Context Authorization

**User Story:** As a security engineer, I want the API adapter to decode JWTs and enforce a tenant-context boundary, so that authenticated users can only access tenants they are mapped to (BOLA defense).

#### Acceptance Criteria

1. WHEN a request carries an `Authorization` header bearer token whose signature is valid and whose expiry (`exp`) is in the future, and whose `active_tenant_context` value is present among the token's `tenant_mappings`, THE Auth_Guard SHALL return a TenantContext whose `user_id` equals the token subject, whose `tenant_id` equals `active_tenant_context`, and whose `schema_name` and `scopes` are taken from the resolved tenant mapping.
2. IF the bearer token signature is invalid, the token is malformed, or the token's expiry (`exp`) is at or before the current time, THEN THE Auth_Guard SHALL raise an HTTP 401 error and SHALL NOT proceed to tenant-mapping resolution.
3. IF the token's `active_tenant_context` is not present among the user's `tenant_mappings`, THEN THE Auth_Guard SHALL raise an HTTP 403 error and SHALL NOT return a TenantContext.
4. WHEN resolving the tenant mapping, THE Auth_Guard SHALL select the first mapping in `tenant_mappings` order whose `tenant_id` equals `active_tenant_context` and SHALL NOT override that selection with any later mapping.
5. THE Auth_Guard SHALL resolve the TenantContext as a pure function of the token without mutating global state.
6. THE API_Adapter SHALL expose an unauthenticated `GET /health` liveness endpoint as the only route that does not require a resolved TenantContext.
7. IF a request to any route other than `GET /health` omits the `Authorization` header or supplies an empty bearer token, THEN THE Auth_Guard SHALL raise an HTTP 401 error and SHALL NOT return a TenantContext.

### Requirement 6: GraphQL Endpoint Stub

**User Story:** As a frontend developer, I want a GraphQL endpoint whose schema shape matches the PRD, so that the client can integrate against the real perimeter contract before business logic exists.

#### Acceptance Criteria

1. THE GraphQL_Endpoint SHALL serve, at `POST /graphql`, a schema exposing a `Query` type with the operations `getAccountBalances`, `getTransactionLedger`, and `getPrivateDocumentUrl` and a `Mutation` type with the operations `bookManualJournalEntry` and `overrideAiReconciliation`, matching the PRD §3.1 contract.
2. WHEN a `Query` or `Mutation` operation that accepts a `tenantId` argument is executed, THE GraphQL_Endpoint SHALL require a TenantContext resolved by the Auth_Guard before invoking that operation's resolver.
3. IF a `Query` or `Mutation` operation that accepts a `tenantId` argument is executed without a TenantContext resolved by the Auth_Guard, THEN THE GraphQL_Endpoint SHALL return a GraphQL error response indicating missing authorization, SHALL NOT invoke the operation's resolver, and SHALL NOT return tenant data.
4. IF a `Query` or `Mutation` operation is executed with a `tenantId` argument that does not equal the `tenant_id` of the resolved TenantContext, THEN THE GraphQL_Endpoint SHALL return a GraphQL error response indicating an authorization failure, SHALL NOT invoke the operation's resolver, and SHALL NOT return tenant data.
5. WHEN the GraphQL_Endpoint returns a monetary field, THE GraphQL_Endpoint SHALL return the value as a string identical to the source value, without parsing it into a floating-point representation and without applying any rounding or numeric conversion.
6. THE GraphQL_Endpoint SHALL type every monetary field — `AccountBalance.balance`, `LedgerEntry.debits`, `LedgerEntry.credits`, `JournalLineInput.debitAmount`, and `JournalLineInput.creditAmount` — as the GraphQL `String` type to avoid IEEE-754 decimal rounding.

### Requirement 7: WebSocket Chat Router

**User Story:** As a developer, I want a WebSocket chat router that validates and routes message envelopes, so that real-time bridge and direct-message flows have a working transport stub.

#### Acceptance Criteria

1. WHEN a client initiates a WebSocket handshake to `/ws/chat`, THE WS_Chat_Router SHALL accept the connection and SHALL keep it open to receive subsequent ChatEnvelope messages.
2. WHEN the WS_Chat_Router receives a ChatEnvelope whose `scope` equals `"bridge"` and whose `routing` contains a non-empty `tenant_id`, THE WS_Chat_Router SHALL return to the sending client an acknowledgement frame with status equal to `"routed"`.
3. WHEN the WS_Chat_Router receives a ChatEnvelope whose `scope` equals `"dm"` and whose `routing` contains a non-empty `recipient_user_id`, THE WS_Chat_Router SHALL return to the sending client an acknowledgement frame with status equal to `"routed"`.
4. IF a received ChatEnvelope has a `scope` value other than `"bridge"` or `"dm"`, THEN THE WS_Chat_Router SHALL return to the sending client an error frame indicating an unsupported scope and SHALL keep the WebSocket connection open.
5. IF a `"bridge"` ChatEnvelope omits `tenant_id` in `routing` or provides an empty `tenant_id`, or a `"dm"` ChatEnvelope omits `recipient_user_id` in `routing` or provides an empty `recipient_user_id`, THEN THE WS_Chat_Router SHALL return to the sending client an error frame indicating the missing required routing field and SHALL keep the WebSocket connection open.
6. IF a received message is not valid JSON or does not contain a `scope` field, THEN THE WS_Chat_Router SHALL return to the sending client an error frame indicating an invalid message envelope and SHALL keep the WebSocket connection open.

### Requirement 8: Rust Core Ledger gRPC Server

**User Story:** As a backend engineer, I want a Rust gRPC server matching the PRD's ledger.proto, so that the API adapter can invoke the transactional core over the real internal contract.

#### Acceptance Criteria

1. THE Ledger_Core SHALL compile the `ledger.proto` contract via `prost`/`tonic-build` during the build with zero compilation errors and implement the `Core_Ledger_Engine` service exposing both the `CommitTransaction` and `RebuildProjections` RPCs.
2. WHEN the Ledger_Core process starts, THE Ledger_Core SHALL bind a gRPC server to `0.0.0.0:50051` and begin accepting connections within 10 seconds of process launch.
3. IF the Ledger_Core cannot bind to `0.0.0.0:50051` (for example, the port is already in use), THEN THE Ledger_Core SHALL terminate startup with a non-zero exit status and emit an error indicating the bind failure.
4. WHEN the Core_Ledger_Engine receives a valid `CommitTransactionRequest` whose `expected_version` is an integer in the range 0 to 9,223,372,036,854,775,806, THE Core_Ledger_Engine SHALL return, within 500 milliseconds, a `CommitTransactionResponse` whose `dynamic_version` equals the request's `expected_version` plus one.
5. WHEN the Core_Ledger_Engine returns a `CommitTransactionResponse` for a valid `CommitTransactionRequest`, THE Core_Ledger_Engine SHALL set `is_success` = true, `execution_code` = 0, and `tracking_error` = empty string.
6. IF the Core_Ledger_Engine receives a `CommitTransactionRequest` that fails validation (for example, a missing required field or an `expected_version` outside the range 0 to 9,223,372,036,854,775,806), THEN THE Core_Ledger_Engine SHALL return a `CommitTransactionResponse` with `is_success` = false, a non-zero `execution_code`, and a non-empty `tracking_error` indicating the validation failure, without mutating ledger state.
7. WHEN the Core_Ledger_Engine receives two `CommitTransactionRequest` messages with identical field values, THE Core_Ledger_Engine SHALL return two `CommitTransactionResponse` messages with identical field values.
8. WHEN the Core_Ledger_Engine receives a `RebuildProjectionsRequest`, THE Core_Ledger_Engine SHALL return a `RebuildProjectionsResponse` indicating completion of the projection rebuild within 500 milliseconds.

### Requirement 9: gRPC Channel Failure Handling

**User Story:** As a user, I want the API to degrade gracefully when the ledger core is unreachable, so that a transient outage surfaces as a recoverable error rather than a crash.

#### Acceptance Criteria

1. IF the API_Adapter cannot establish a gRPC channel to the Ledger_Core at `:50051` within a 5-second connection-attempt timeout while forwarding a `CommitTransaction` command, THEN THE API_Adapter SHALL return a `TransactionStatus` with `success` = false and a non-empty `errorDetails` field indicating that the Ledger_Core was unreachable.
2. IF a `CommitTransaction` command forwarded to the Ledger_Core does not receive a response within a 5-second RPC deadline, THEN THE API_Adapter SHALL return a `TransactionStatus` with `success` = false and a non-empty `errorDetails` field indicating that the request exceeded its deadline.
3. IF any gRPC channel failure occurs while forwarding a command to the Ledger_Core, THEN THE API_Adapter SHALL handle the error without terminating its process and SHALL remain available to serve subsequent requests.

### Requirement 10: Shared Packages

**User Story:** As a maintainer, I want shared UI and config packages, so that components and tooling baselines have a single source of truth across the workspace.

#### Acceptance Criteria

1. THE Shared_UI_Package SHALL provide the Shadcn-derived primitives and the Data_Table component as named exports resolvable through the package's public entry point by the Web_App.
2. THE Web_App SHALL source the Data_Table component solely from the Shared_UI_Package and SHALL NOT define a local duplicate, so that the Data_Table defined in Requirement 4 remains the single implementation across the workspace.
3. THE Shared_Config_Package SHALL provide a TSConfig base that each Node workspace member's TypeScript configuration consumes via `extends` rather than redefining the compiler options locally.
4. THE Shared_Config_Package SHALL provide an ESLint preset that each Node workspace member's ESLint configuration consumes via `import`/`extends` rather than redefining lint rules locally.
5. THE Shared_Config_Package SHALL provide a Prettier preset that each Node workspace member's Prettier configuration consumes via `import`/`extends` rather than redefining formatting options locally.
