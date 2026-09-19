# Requirements Document

## Introduction

This document specifies the requirements for the **Financial Engines** feature of the Unified FinOps Engine (codename "LedgerMind") — a net-new capability built on the unified Rust core (`apps/core`). It adds three production facilities:

1. The **Taxation_Engine** — per-tenant tax code management, exact-decimal tax computation (exclusive add-on, inclusive extraction, multi-component/compound rates), taxed journal posting, and period tax reports.
2. The **Accounting_Engine** — chart-of-accounts management, validated journal posting, and financial reporting (trial balance, general ledger, income statement, balance sheet).
3. The **Copilot REST API and Tool_Registry** — an HTTP/JSON perimeter for every copilot capability plus a typed tool surface the copilot (and external agents) can invoke, with scope-gated writes still routed through the single Command_Gate.
4. The **Media_Bucket** — per-tenant object storage for media files (upload, retrieve, list, delete) backed by the local filesystem or Azure Blob Storage, with short-lived SAS read/write URLs on the Azure backend.

The GraphQL schema is contract-frozen by the golden parity suite (`tests/golden/sdl.txt`), so all new surface is exposed as versioned REST under `/api/v1/*`, reusing the same bearer-token `Auth_Guard` and deny-by-default `RBAC_Scope_Guard` semantics. All money crosses the boundary as Monetary_Strings (`NUMERIC(28,4)`, exactly four fractional digits) — never binary float.

### Context from prior specs

- **`unified-core-port` (complete):** `apps/core` is one Rust binary owning the GraphQL perimeter, native CQRS write path (`ledger::commit` + same-transaction projections), tenant routing (`db::routing`), the Document_Vault (`tenant_documents` + Azure read-SAS), `/ws/chat`, and the dsir-backed advisory copilot (`copilot::engine` + `copilot::command_gate` + `copilot::store` over the `ai_*` tables).
- The `tenant_template` migration set is applied per tenant schema by `db::provisioner`; new tenant tables join that set as a new fold-in revision.
- Tenant isolation, exact-money rendering (`render::format_money`), and fail-closed audit (`ai_action_audit`) invariants apply to everything added here.

## Glossary

- **Tax_Code**: A tenant-scoped tax definition (code, name, jurisdiction, one or more percentage-rate components mapped to tax accounts, inclusive/exclusive default) stored in the new `tax_codes` table.
- **Tax_Component**: One named percentage rate inside a `Tax_Code` (for example CGST 9% + SGST 9% inside GST18), each mapped to its own ledger `account_number`.
- **Tax_Posting**: A persisted record (new `tax_postings` table) linking a posted ledger line to a `Tax_Code`, carrying `direction` (`OUTPUT` | `INPUT`), `base_amount`, and `tax_amount`, written inside the same event transaction as the journal projection.
- **Accounting_Engine**: The module owning chart-of-accounts management and financial reports over `chart_of_accounts` + `projected_ledger_entries`.
- **Journal_Spec**: A validated journal entry request (description, value_date, balanced lines) that the Accounting_Engine commits only through the native `ledger::commit` path.
- **Trial_Balance**: Per-account debit/credit activity and net balance for a period, with a balanced invariant (total debits == total credits).
- **Copilot_Tool**: A typed, scope-mapped, JSON-schema-described function invocable via `POST /api/v1/copilot/tools/invoke`; read tools run tenant-scoped reads, write tools route exclusively through `copilot::command_gate`.
- **Media_Object**: A stored media file's metadata row (`media_objects` table): id, bucket, object key, content type, byte size, SHA-256 checksum, original filename, uploader, creation time.
- **Media_Backend**: The pluggable byte store — `local` (filesystem under `MEDIA_STORAGE_ROOT`) or `azure` (Azure Blob container `MEDIA_CONTAINER`, account settings from `AZURE_STORAGE_ACCOUNT_*`).

## Requirements

### Requirement 1 — Accounting engine: accounts and journal posting

**User Story:** As a finance manager, I want to manage the chart of accounts and post validated journal entries, so that the tenant ledger stays balanced and auditable.

#### Acceptance Criteria

1. WHEN a client calls `POST /api/v1/accounts` with a unique `account_number`, an `account_name`, and an `account_type` in {ASSET, LIABILITY, EQUITY, REVENUE, EXPENSE}, THE Accounting_Engine SHALL record an `ACCOUNT_UPSERT` event through `ledger::commit` and project the account into `chart_of_accounts` inside the same transaction.
2. WHEN a client calls `POST /api/v1/journal-entries`, THE Accounting_Engine SHALL reject the request with a `BAD_USER_INPUT` error WHEN the entry has fewer than one line, any line has a negative amount, any line carries both a non-zero debit and a non-zero credit, any amount fails decimal parsing, or total debits do not equal total credits.
3. IF a journal line names a `chart_of_accounts` row that does not exist, THEN the projection SHALL create the account seeded with the line's net effect (existing upsert semantics preserved), and WHEN a line supplies optional `account_name`/`account_type`, THEN an inserted account SHALL carry those values while an existing account SHALL keep its stored name and type.
4. WHEN a client calls `GET /api/v1/accounts` or `GET /api/v1/accounts/{account_number}`, THE Accounting_Engine SHALL return exact Monetary_String balances read through the acting tenant's scoped connection only.
5. WHEN journal posting succeeds, THE Accounting_Engine SHALL respond `{success: true, aggregate_version}` matching the `ledger::commit` outcome contract.

### Requirement 2 — Accounting engine: financial reports

**User Story:** As a finance manager, I want period reports computed from the projected ledger, so that I can review financial position without exporting data.

#### Acceptance Criteria

1. WHEN a client calls `GET /api/v1/reports/trial-balance?start&end`, THE Accounting_Engine SHALL return one row per active account with `debit_total`, `credit_total`, and `net_balance` Monetary_Strings plus totals whose `debits` equal `credits`.
2. WHEN a client calls `GET /api/v1/reports/income-statement` or `GET /api/v1/reports/balance-sheet`, THE Accounting_Engine SHALL group balances by `account_type` — REVENUE/EXPENSE for the income statement with a `net_income` total, and ASSET/LIABILITY/EQUITY for the balance sheet with `assets == liabilities + equity` stated as reported totals.
3. WHEN a client calls `GET /api/v1/ledger/{account_number}`, THE Accounting_Engine SHALL return that account's projected entries ordered by `posted_at`, each with a running `balance` Monetary_String.
4. WHEN `start`/`end` are supplied, THE Accounting_Engine SHALL filter on `posted_at` bounds and SHALL reject malformed dates with `BAD_USER_INPUT`.

### Requirement 3 — Taxation engine: tax codes and computation

**User Story:** As a finance manager, I want to define tax codes with multiple rate components and compute taxes exactly, so that tax math is reproducible and auditable.

#### Acceptance Criteria

1. WHEN a client calls `POST /api/v1/tax/codes` with `code`, `name`, `jurisdiction`, `inclusive`, and at least one component `{name, rate, account_number}` where `rate` is a non-negative decimal percent (e.g. `"18"` = 18%), THE Taxation_Engine SHALL persist the `Tax_Code` in the acting tenant's `tax_codes` table; duplicate `code` SHALL conflict.
2. WHEN a client calls `POST /api/v1/tax/compute` with `amount` and `tax_code`, THE Taxation_Engine SHALL return `{base_amount, tax_amount, gross_amount, components[]}` as Monetary_Strings: for exclusive codes `tax_amount = round4(base * rate)` per component and `gross = base + Σtax`; for inclusive codes `base = round4(gross / divisor)` (divisor = 1 + Σrates, or Π(1+rate_i) for compound components) and each component is `round4(base * rate)` with the rounding residual assigned to the final component so `base + Σcomponents == gross` exactly.
3. WHEN computation runs, THE Taxation_Engine SHALL use only `Decimal` arithmetic quantized half-even to four fractional digits — never a binary float.
4. WHEN a client calls `GET /api/v1/tax/codes` or `GET /api/v1/tax/codes/{code}`, THE Taxation_Engine SHALL return the acting tenant's codes only; deactivation via `DELETE /api/v1/tax/codes/{code}` SHALL set `is_active = false` without deleting history.

### Requirement 4 — Taxation engine: taxed postings and reporting

**User Story:** As a finance manager, I want journal postings that carry tax to record auditable tax lines, so that periodic tax returns are derivable from the ledger.

#### Acceptance Criteria

1. WHEN a client calls `POST /api/v1/tax/post` with balanced `{description, value_date, lines[]}` where a line may carry `tax_code` and `tax_direction` (OUTPUT|INPUT), THE Taxation_Engine SHALL expand each taxed line per the code's mode — exclusive: the line keeps its amount and one extra same-side line per component posts the tax to the component account; inclusive: the line posts `base` and one extra same-side line per component posts each tax share — and SHALL commit the resulting journal through `ledger::commit` only.
2. WHEN a taxed posting commits, THE projection SHALL insert one `tax_postings` row per component inside the same transaction as the journal projection; a projection failure SHALL roll back the event, the ledger lines, and the tax postings atomically.
3. WHEN any expanded journal is unbalanced, THE Taxation_Engine SHALL reject the posting BEFORE any write with a `BAD_USER_INPUT` naming the computed debit/credit totals.
4. WHEN a client calls `GET /api/v1/tax/report?start&end`, THE Taxation_Engine SHALL aggregate `tax_postings` per code into `{taxable_base, tax_collected, tax_paid, net_payable}` Monetary_Strings plus grand totals.

### Requirement 5 — Copilot REST API and tool registry

**User Story:** As an integrator, I want HTTP endpoints for every copilot capability and a typed tool surface, so that agents can ground on live tenant data while writes stay gated.

#### Acceptance Criteria

1. THE system SHALL expose `GET /api/v1/copilot/tools` returning every `Copilot_Tool` as `{name, description, parameters (JSON Schema), required_scope}` and `POST /api/v1/copilot/tools/invoke` executing `{tool, arguments}`.
2. WHEN a tool is invoked, THE Copilot_Engine SHALL deny the call when the acting context lacks the tool's `required_scope` — a denied result with no side effects — and SHALL append an `ai_action_audit` record (capability `TOOL`) BEFORE relying on any outcome for permitted calls.
3. WHEN a write-typed tool (`submit_journal_entry`) is invoked, THE Copilot_Engine SHALL route the mapped `Scope_Gated_Action` through `copilot::command_gate` only; no tool SHALL write `events`, `chart_of_accounts`, or `projected_ledger_entries` directly.
4. THE system SHALL expose REST endpoints for the existing capabilities — `POST /api/v1/copilot/chat`, `GET /api/v1/copilot/sessions/{id}`, `POST /api/v1/copilot/suggest`, `GET /api/v1/copilot/suggestions`, `POST /api/v1/copilot/suggestions/{id}/accept`, `POST /api/v1/copilot/reconciliations`, `POST /api/v1/copilot/reconciliations/{id}/accept`, `POST /api/v1/copilot/reconciliations/{id}/reject`, `GET`/`POST /api/v1/copilot/automations` — delegating 1:1 to `copilot::engine` and preserving its audit-first/advisory-only semantics.
5. WHEN a tool argument fails validation, THE API SHALL return `BAD_USER_INPUT` naming the argument; unknown tool names SHALL return `NOT_FOUND`.

### Requirement 6 — Media bucket storage

**User Story:** As a finance manager, I want to store and retrieve media files (receipts, scans) per tenant, so that documents are organized and retrievable without sharing the document vault's fixed registry.

#### Acceptance Criteria

1. WHEN a client calls `POST /api/v1/media` with raw bytes, `content-type`, and a filename, THE Media_Bucket SHALL store the bytes under an object key namespaced by tenant (`{tenant_id}/{yyyy}/{mm}/{uuid}/{sanitized_name}`), record a `media_objects` row, and return the object's metadata including its SHA-256 checksum.
2. WHEN a client calls `GET /api/v1/media/{id}`, THE Media_Bucket SHALL return the stored bytes with the recorded `content-type` (local backend) or a short-lived read-SAS URL response (azure backend); a media object absent from the acting tenant's registry SHALL return `FORBIDDEN`.
3. WHEN a client calls `GET /api/v1/media`, THE Media_Bucket SHALL return the acting tenant's object metadata list only; `DELETE /api/v1/media/{id}` SHALL remove the bytes and the registry row.
4. WHEN `MEDIA_STORAGE_BACKEND=azure`, `POST /api/v1/media/upload-url` SHALL mint a time-bounded create/write SAS for a server-generated object key (15-minute TTL, matching the vault's least-privilege posture).
5. THE Media_Bucket SHALL reject uploads exceeding `MEDIA_MAX_UPLOAD_BYTES` (default 25 MiB) with `PAYLOAD_TOO_LARGE` and SHALL sanitize filenames to basename-only printable characters.

### Requirement 7 — Perimeter, tenancy, and schema evolution

**User Story:** As a security reviewer, I want the new surface to honor the platform's isolation invariants, so that no new code path leaks tenant data or bypasses authorization.

#### Acceptance Criteria

1. THE REST endpoints SHALL resolve `TenantContext` from the bearer token exactly like the GraphQL perimeter (canonical verifier first, legacy HS256 fallback); unauthenticated requests SHALL return 401 `UNAUTHENTICATED`, missing scopes SHALL return 403 `FORBIDDEN`.
2. THE new tenant tables (`tax_codes`, `tax_postings`, `media_objects`) SHALL be created by a new `tenant_template` migration revision and SHALL appear in the schema-diff fold-in list.
3. THE GraphQL SDL and golden request/response fixtures SHALL remain byte-unchanged by this feature.
4. WHEN `GET /health` is called, THE service SHALL answer the parity body `{"status":"ok"}` without authentication.
