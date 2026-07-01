# Implementation Plan: FinOps Platform Scaffold

## Overview

This plan builds the polyglot monorepo scaffold for the Unified FinOps Engine incrementally, from the shared workspace root outward to the runnable services. The sequence is: (1) Turborepo workspace root, (2) `packages/config` tooling baseline, (3) `packages/ui` shared components with the `DataTable`, (4) `apps/web` Next.js frontend foundation, (5) `apps/api` FastAPI inbound adapter, (6) `apps/ledger` Rust gRPC core, and (7) cross-service integration wiring.

Each task builds on prior tasks and ends with everything wired together so there is no orphaned code. Languages follow the design: TypeScript/React for `web` and `ui`, Python (managed by `uv`) for `api`, and Rust (managed by `cargo`) for `ledger`. Testing follows the design's strategy — unit tests plus property-based tests (Hypothesis / proptest / fast-check) and integration tests for the CQRS command path and a WebSocket smoke test.

## Tasks

- [x] 1. Establish Turborepo workspace root
  - [x] 1.1 Create the workspace root manifests and toolchain config
    - Create root `package.json` declaring NPM workspaces for `apps/*` and `packages/*` and root `dev`/`build`/`lint`/`test` scripts that fan out via Turbo
    - Create `turbo.json` defining `build` (with `^build` topological dependency and `.next/**`, `dist/**`, `target/**` outputs), `dev` (cache off, persistent), `lint`, and `test` tasks
    - Create `.npmrc` and a root `.gitignore` covering Node, Python (`.venv`), and Rust (`target/`) artifacts
    - _Requirements: 1.1, 1.2, 1.3, 1.6_

- [x] 2. Build the shared tooling config package (`packages/config`)
  - [x] 2.1 Create the Shared_Config_Package baseline presets
    - Create `packages/config/package.json` with a public name (e.g. `@finops/config`) exporting the presets
    - Add `tsconfig.base.json` (strict, ES2022, Bundler resolution, `jsx: preserve`), `eslint-preset.js`, and `prettier-preset.js`
    - _Requirements: 10.3, 10.4, 10.5_

- [x] 3. Build the shared UI package (`packages/ui`)
  - [x] 3.1 Scaffold the Shared_UI_Package and Shadcn-derived primitives
    - Create `packages/ui/package.json` (name `@finops/ui`), `tsconfig.json` extending `@finops/config`, and ESLint/Prettier configs importing the shared presets
    - Implement at least one Shadcn-derived primitive (e.g. `Button`) under `src/components/` and re-export all primitives from `src/index.ts`
    - _Requirements: 10.1, 2.6_

  - [x] 3.2 Implement the high-density `DataTable` component
    - Build `DataTable<TData, TValue>` on `@tanstack/react-table` accepting `columns` and `data`, with `enableRowSelection` (default true) and `stickyHeader` (default true)
    - Render exactly N body rows for N data items plus one header row; derive rows from a separate row model without mutating `data`
    - Pin the header row when `stickyHeader` is enabled; expose the selected-row count and render the floating `Selection_Bar` only when the count is greater than zero
    - Export `DataTable` as a named export from `src/index.ts`
    - _Requirements: 4.1, 4.2, 4.3, 4.4, 4.5, 4.6, 4.7, 10.1, 10.2_

  - [x] 3.3 Write property test for DataTable row fidelity
    - **Property 5: Table fidelity** — for arbitrary `data` arrays, render exactly `|data|` body rows and confirm `data` is never mutated (fast-check)
    - **Validates: Requirements 4.2, 4.4**

  - [x] 3.4 Write property test for selection-bar visibility
    - **Property 6: Selection bar visibility** — for arbitrary selection states, the reported selected count equals the number of checked rows and the `Selection_Bar` is visible iff that count is greater than zero (fast-check)
    - **Validates: Requirements 4.5, 4.6, 4.7**

  - [x] 3.5 Write unit tests for DataTable and primitives
    - Test empty-data case (one header row, zero body rows), sticky-header class application, and the Shadcn primitive render
    - _Requirements: 4.2, 4.3, 10.1_

- [x] 4. Checkpoint - shared packages build and test
  - Ensure all tests pass, ask the user if questions arise.

- [x] 5. Build the Next.js frontend foundation (`apps/web`)
  - [x] 5.1 Scaffold the Next.js 14 App Router app with shared config and design tokens
    - Create `apps/web` as a Next.js 14 App Router + TypeScript app with `build`/`dev`/`lint`/`test` scripts; `tsconfig.json`, ESLint, and Prettier all derive from `@finops/config`
    - Configure `tailwind.config.ts` with the Design_Tokens palette (`bg`, `surface`, `ink`, `muted`, `accent`, `border`) and font families (Inter sans, JetBrains Mono mono); wire font faces and base styles in `app/globals.css`
    - _Requirements: 2.1, 2.2, 2.3, 2.6_

  - [x] 5.2 Implement the Dashboard_Layout shell
    - Build `DashboardLayout`, `Sidebar` (constant 240px), and `TopNav` under `components/`; render children only in the fluid main content region
    - Keep the sidebar fixed at 240px and the top nav fixed in position while the main region scrolls; main region width = viewport width minus 240px
    - Wire `DashboardLayout` into `app/layout.tsx` (or the `(dashboard)` route group layout)
    - _Requirements: 3.1, 3.2, 3.3, 3.4, 3.5, 3.6_

  - [x] 5.3 Build the ledger page consuming the shared DataTable
    - Define `LedgerRow` type and `ledgerColumns` in `lib/columns.tsx` with `tabular-nums`, right-aligned monetary cells
    - Render `app/(dashboard)/ledger/page.tsx` using `DataTable` imported from `@finops/ui` (no local duplicate) with fixture rows
    - _Requirements: 2.4, 2.5, 10.2_

  - [x] 5.4 Write unit tests for the frontend foundation
    - Test sidebar width constancy, children-into-content-region routing, `tabular-nums` on monetary cells, and that the page imports `DataTable` from `@finops/ui`
    - _Requirements: 2.4, 2.5, 3.1, 3.2, 3.3_

- [x] 6. Checkpoint - frontend builds and renders
  - Ensure all tests pass, ask the user if questions arise.

- [x] 7. Build the FastAPI inbound adapter (`apps/api`)
  - [x] 7.1 Scaffold the uv project and Turbo script shim
    - Create `apps/api/pyproject.toml` (managed by `uv`) with `fastapi`, `uvicorn`, `strawberry-graphql`, `pyjwt`, `websockets`, and dev deps (`pytest`, `hypothesis`, gRPC libs)
    - Create `apps/api/package.json` shim mapping `dev`/`build`/`lint`/`test` to `uv run` commands so Turbo orchestrates the Python toolchain
    - Add `src/finops_api/main.py` exposing the FastAPI app and an unauthenticated `GET /health` liveness route
    - _Requirements: 1.6, 5.6_

  - [x] 7.2 Implement the JWT/tenant-context Auth_Guard
    - Implement `TenantMapping`/`TenantContext` dataclasses and `get_tenant_context` in `auth.py` reading `JWT_SIGNING_SECRET` from the environment
    - Decode/verify the JWT (HS256), enforce `exp`, raise 401 on invalid/malformed/expired tokens before mapping resolution, and raise 401 on missing/empty bearer tokens
    - Resolve the first mapping whose `tenant_id` equals `active_tenant_context`; raise 403 if none match; return a `TenantContext` purely without global mutation
    - _Requirements: 5.1, 5.2, 5.3, 5.4, 5.5, 5.7_

  - [x] 7.3 Write property test for the BOLA boundary
    - **Property 1: JWT boundary (BOLA)** — for arbitrary `tenant_mappings`/`active_tenant_context` pairs, if the active context is not among the mappings, `get_tenant_context` raises 403 and never returns a context (Hypothesis)
    - **Validates: Requirements 5.3, 5.4**

  - [x] 7.4 Write property test for JWT authentication
    - **Property 2: JWT authentication** — for arbitrary tokens with invalid signatures, `get_tenant_context` raises 401 and never reaches mapping resolution (Hypothesis)
    - **Validates: Requirements 5.2, 5.7**

  - [x] 7.5 Implement the GraphQL_Endpoint stub
    - Define the Strawberry schema in `graphql_schema.py` mirroring PRD §3.1: `Query` (`getAccountBalances`, `getTransactionLedger`, `getPrivateDocumentUrl`) and `Mutation` (`bookManualJournalEntry`, `overrideAiReconciliation`)
    - Type all monetary fields as `String` and return them verbatim with no float parsing or rounding
    - Inject `TenantContext` via context; require it for `tenantId`-bearing operations and error (without invoking the resolver) when missing or when `tenantId` mismatches the context; mount at `POST /graphql`
    - _Requirements: 6.1, 6.2, 6.3, 6.4, 6.5, 6.6_

  - [x] 7.6 Write property test for monetary string passthrough
    - **Property 8: Monetary string passthrough** — for arbitrary monetary strings, the GraphQL stub returns the value verbatim with no IEEE-754 mutation (Hypothesis)
    - **Validates: Requirements 6.5, 6.6**

  - [x] 7.7 Implement the WS_Chat_Router
    - Build `ws_chat.py` mounting `/ws/chat`, accepting the handshake and keeping the socket open for subsequent `ChatEnvelope` messages
    - Validate `scope` ∈ {`bridge`, `dm`} and the scope-required routing key (`tenant_id` for bridge, `recipient_user_id` for dm); return `{status: "routed"}` ack on success
    - Return error frames (keeping the socket open) for unsupported scope, missing/empty routing keys, and invalid/non-JSON or scope-less envelopes
    - _Requirements: 7.1, 7.2, 7.3, 7.4, 7.5, 7.6_

  - [x] 7.8 Write property test for WebSocket envelope routing
    - **Property 7: WS routing validity** — for arbitrary envelopes, routing returns an ack iff `scope` ∈ {bridge, dm} and the scope-required routing key is present (Hypothesis)
    - **Validates: Requirements 7.2, 7.3, 7.4, 7.5, 7.6**

  - [x] 7.9 Write unit tests for the Auth_Guard, GraphQL, and health route
    - Test 401/403/success paths for `get_tenant_context`, GraphQL `tenantId` mismatch errors, and the unauthenticated `/health` route
    - _Requirements: 5.1, 5.6, 6.2, 6.3, 6.4_

- [x] 8. Checkpoint - API adapter serves and tests pass
  - Ensure all tests pass, ask the user if questions arise.

- [x] 9. Build the Rust core ledger gRPC server (`apps/ledger`)
  - [x] 9.1 Scaffold the cargo project, proto, and Turbo script shim
    - Create `apps/ledger/Cargo.toml` (`tonic`, `prost`, `tokio`, build-dep `tonic-build`), `proto/ledger.proto` matching PRD §3.2, and `build.rs` compiling the proto via `tonic-build`
    - Create `apps/ledger/package.json` shim mapping `dev`/`build`/`lint`/`test` to `cargo` commands so Turbo orchestrates the Rust toolchain
    - _Requirements: 1.6, 8.1_

  - [x] 9.2 Implement the Core_Ledger_Engine gRPC server and handlers
    - Implement `LedgerService` with `commit_transaction` returning `dynamic_version = expected_version + 1`, `is_success = true`, `execution_code = 0`, `tracking_error = ""` for valid requests within the version range
    - Return a failure response (`is_success = false`, non-zero `execution_code`, non-empty `tracking_error`, no state mutation) for out-of-range/invalid requests; implement `rebuild_projections` returning completion
    - Bind the `tonic` server to `0.0.0.0:50051` in `main.rs`, accepting connections at startup and exiting non-zero with an error on bind failure
    - _Requirements: 8.1, 8.2, 8.3, 8.4, 8.5, 8.6, 8.8_

  - [x] 9.3 Write property test for version monotonicity
    - **Property 3: Version monotonicity (stub)** — for arbitrary in-range `expected_version`, `commit_transaction` returns `dynamic_version = expected_version + 1` with the success fields set (proptest)
    - **Validates: Requirements 8.4, 8.5**

  - [x] 9.4 Write property test for determinism
    - **Property 4: Determinism** — for any two requests with identical fields, `commit_transaction` returns identical responses (proptest)
    - **Validates: Requirements 8.7**

  - [x] 9.5 Write unit tests for the gRPC handlers
    - Test the validation-failure path (out-of-range version) and the `rebuild_projections` completion response
    - _Requirements: 8.6, 8.8_

- [x] 10. Checkpoint - ledger core builds and tests pass
  - Ensure all tests pass, ask the user if questions arise.

- [x] 11. Wire the CQRS command path and cross-service integration
  - [x] 11.1 Implement the API-to-ledger gRPC client with failure handling
    - Add a gRPC client in `apps/api` that forwards `bookManualJournalEntry` mutations to the Ledger_Core as `CommitTransaction` calls and maps the response to `TransactionStatus{success, aggregateVersion}`
    - On connect failure (5s connection timeout), RPC deadline exceeded (5s), or any channel failure, return `TransactionStatus{success: false, errorDetails}` without crashing the process
    - _Requirements: 9.1, 9.2, 9.3_

  - [x] 11.2 Write integration test for the CQRS command path
    - Bring up `api` + `ledger` together; assert `bookManualJournalEntry` returns a `TransactionStatus` with `aggregateVersion = expected_version + 1` (Flow 1)
    - _Requirements: 8.4, 9.3_

  - [x] 11.3 Write WebSocket smoke test
    - Connect to `/ws/chat`, send a `bridge` envelope, and assert the `routed` acknowledgement
    - _Requirements: 7.1, 7.2_

  - [x] 11.4 Verify workspace-wide build orchestration
    - **Property 9: Workspace resolvability** — assert `turbo build` succeeds only when every workspace member's own `build` succeeds (topological `^build`)
    - **Validates: Requirements 1.3, 1.4**

- [x] 12. Final checkpoint - full workspace builds and all tests pass
  - Ensure all tests pass, ask the user if questions arise.

## Notes

- Tasks marked with `*` are optional test tasks and can be skipped for a faster MVP, but they encode the design's correctness properties and are recommended.
- Each task references specific requirements acceptance criteria for traceability.
- Property tests use Hypothesis (Python/`api`), proptest (Rust/`ledger`), and fast-check (TypeScript/`web`+`ui`), placed close to the implementation they validate so regressions surface early.
- Checkpoints provide incremental validation between the major pillars (config/ui, web, api, ledger, integration).
- The scaffold favors contract fidelity over business logic; dummy handlers exercise the real wire protocols (GraphQL, gRPC, WebSocket, JWT).

## Task Dependency Graph

```json
{
  "waves": [
    { "id": 0, "tasks": ["1.1"] },
    { "id": 1, "tasks": ["2.1"] },
    { "id": 2, "tasks": ["3.1", "9.1"] },
    { "id": 3, "tasks": ["3.2", "7.1", "9.2"] },
    { "id": 4, "tasks": ["3.3", "3.4", "3.5", "5.1", "7.2", "7.5", "7.7", "9.3", "9.4", "9.5"] },
    { "id": 5, "tasks": ["5.2", "7.3", "7.4", "7.6", "7.8", "7.9", "11.1"] },
    { "id": 6, "tasks": ["5.3", "11.2", "11.3"] },
    { "id": 7, "tasks": ["5.4", "11.4"] }
  ]
}
```
