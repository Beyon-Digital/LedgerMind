# 🏦 LedgerMind

> **AI-Powered Full-Stack Accounting Management Platform**  
> A virtual CA and accountant for everyone — from seasoned CFOs to first-time business owners.

[![Python 3.12+](https://img.shields.io/badge/Python-3.12+-green.svg)](https://python.org)
[![Vite + React](https://img.shields.io/badge/Vite%20+%20React-18-blue.svg)](https://vitejs.dev)
[![Architecture: Hexagonal](https://img.shields.io/badge/Architecture-Hexagonal-purple.svg)](#architecture)
[![Compliance: Multi-country](https://img.shields.io/badge/Compliance-US%20%7C%20UK%20%7C%20EU%20%7C%20IN%20%7C%20AU-orange.svg)](#compliance-adapters)

-----

## Table of Contents

- [Overview](#overview)
- [Core Features](#core-features)
- [Architecture](#architecture)
- [Tech Stack](#tech-stack)
- [Project Structure](#project-structure)
- [Modules](#modules)
- [AI Copilot](#ai-copilot)
- [Compliance Adapters](#compliance-adapters)
- [Permissioning System](#permissioning-system)
- [Database Adapters](#database-adapters)
- [Real-Time Collaboration](#real-time-collaboration)
- [Event Sourcing & Audit Trail](#event-sourcing--audit-trail)
- [Dual UX: Simple vs Pro Mode](#dual-ux-simple-vs-pro-mode)
- [Getting Started](#getting-started)
- [Environment Variables](#environment-variables)
- [API Reference](#api-reference)
- [Contributing](#contributing)
- [Roadmap](#roadmap)

-----

## Overview

LedgerMind is a production-grade, full-stack accounting management application built around a **Hexagonal (Ports & Adapters) architecture**. It functions as a virtual Certified Accountant, combining double-entry bookkeeping, real-time financial intelligence, and a powerful AI Copilot to automate the accounting lifecycle end-to-end.

> **Implementation status note:** the repository currently contains a working authenticated core slice (auth, ledger, trial balance, audit log, and frontend auth/ledger/dashboard integration) plus scaffolded placeholders for the remaining planned modules.

### Who is this for?

|User Type                   |Experience   |How LedgerMind Helps                                         |
|----------------------------|-------------|-------------------------------------------------------------|
|**Business Owners**         |Non-technical|AI-guided Simple Mode with natural language interface        |
|**CFOs / Controllers**      |Advanced     |Full Pro Mode with CQRS-driven power features                |
|**Certified Accountants**   |Expert       |Extensible rule engine, audit trails, multi-entity management|
|**Developers / Integrators**|Technical    |Clean hexagonal ports for plug-and-play extensions           |

### Design Philosophy

LedgerMind is built on five non-negotiable principles:

1. **Domain Purity** — Business logic never depends on infrastructure. Tax engines, databases, and external APIs are all swappable adapters.
1. **Immutable Audit** — Every financial event is event-sourced. The ledger is always replayable and tamper-evident.
1. **AI-First, Human-Approved** — The AI Copilot automates aggressively but never acts without a human approval checkpoint for financial mutations.
1. **Compliance as a Plugin** — Country-specific tax logic is injected via a `TaxCompliancePort`, not hardcoded. Switching from GAAP to IFRS or plugging in ATO rules is a configuration change.
1. **Zero Trust Permissioning** — Every resource access is evaluated against an org-team-user hierarchy with row-level security. No data leaks between tenants or legal entities.

-----

## Core Features

### Financial Modules (v1)

- **General Ledger & Chart of Accounts** — Full double-entry bookkeeping engine powered by `python-accounting`, IFRS/GAAP-compliant financial reports generated on demand
- **Accounts Payable & Receivable** — Invoice lifecycle management, aging schedules, credit/debit notes, supplier and client statements
- **Payroll Processing** — Salary structures, PAYG/PAYE/TDS withholding, payslip generation, statutory compliance per jurisdiction
- **Inventory & Asset Tracking** — Perpetual and periodic inventory, FIFO/weighted-average cost flow, fixed asset depreciation schedules
- **Bank Reconciliation (Plaid)** — OAuth bank account linking, automated transaction import, intelligent reconciliation with suggested matches
- **Financial Statements** — Real-time P&L, Balance Sheet, Cash Flow Statement, Trial Balance — exportable to PDF/Excel

### AI Copilot Capabilities

- Auto-categorise and clean raw bank transactions using LLM + rule heuristics
- Auto-generate double-entry journal entries from natural language or document uploads
- Auto-file tax reports (BAS, VAT return, ITR, 1040) with mandatory human approval gate
- Real-time fraud and anomaly detection using statistical pattern analysis + LLM reasoning
- Natural language financial querying (“What was our gross margin in Q3 vs Q2?”)
- AI-generated cash flow forecasts and financial health narratives

### Infrastructure & Architecture

- Hexagonal architecture with clean domain core
- Full CQRS (Command Query Responsibility Segregation) with separate read/write models
- Complete event sourcing — every field change logged, replayable, and diff-viewable
- Real-time multi-user collaboration via Yjs CRDT + WebSockets
- Pluggable database adapters: SQLite (local) → PostgreSQL (self-hosted) → Supabase/AWS RDS (cloud)
- Multi-tenant org hierarchy: Organisation → Teams → Users with row-level security
- Simple Mode / Pro Mode toggle per user

-----

## Architecture

LedgerMind implements the **Hexagonal Architecture** (also known as Ports and Adapters) combined with **CQRS** and **Event Sourcing**.

```
┌─────────────────────────────────────────────────────────────────────────┐
│                          DRIVING ADAPTERS                               │
│  REST API (FastAPI)  │  WebSocket (FastAPI WS)  │  CLI  │  Celery Tasks │
└──────────────────────────────┬──────────────────────────────────────────┘
                               │  Command Bus / Query Bus
┌──────────────────────────────▼──────────────────────────────────────────┐
│                        APPLICATION LAYER                                 │
│                                                                         │
│   Command Handlers          │          Query Handlers                   │
│   ─────────────────         │          ──────────────                   │
│   CreateJournalEntry        │          GetLedgerBalance                 │
│   ReconcileTransaction      │          GetFinancialStatement            │
│   GeneratePayroll           │          GetAuditTrail                    │
│   FileTaxReport             │          SearchTransactions               │
│   RunAICopilot              │          GetForecast                      │
│                                                                         │
└──────────────────────────────┬──────────────────────────────────────────┘
                               │
┌──────────────────────────────▼──────────────────────────────────────────┐
│                          DOMAIN CORE                                     │
│                                                                         │
│  Aggregates           Value Objects         Domain Events               │
│  ───────────          ─────────────         ─────────────               │
│  LedgerAggregate      Money                 JournalEntryCreated         │
│  InvoiceAggregate     AccountCode           TransactionReconciled       │
│  PayrollAggregate     TaxRate               TaxReportFiled              │
│  AssetAggregate       FiscalPeriod          AnomalyDetected             │
│                                                                         │
│  Domain Services                                                        │
│  ──────────────                                                         │
│  DoubleEntryService   TaxCalculationService   ForecastingService        │
│  ReconciliationService   AnomalyDetectionService                        │
│                                                                         │
└──────────────────────────────┬──────────────────────────────────────────┘
                               │  PORTS (Interfaces)
┌──────────────────────────────▼──────────────────────────────────────────┐
│                        DRIVEN ADAPTERS                                   │
│                                                                         │
│  DATABASE PORT              TAX COMPLIANCE PORT    AI/LLM PORT          │
│  ─────────────              ──────────────────     ──────────           │
│  SQLiteAdapter              USIRSAdapter            AnthropicAdapter    │
│  PostgresAdapter            UKHMRCAdapter           OpenAIAdapter       │
│  SupabaseAdapter            EUVATAdapter            LocalLLMAdapter     │
│  AWSRDSAdapter              IndiaGSTAdapter                             │
│                             AustraliaATOAdapter                         │
│                                                                         │
│  BANK INTEGRATION PORT      STORAGE PORT           EVENT STORE PORT     │
│  ──────────────────         ────────────           ────────────────     │
│  PlaidAdapter               LocalStorageAdapter     PGEventStoreAdapter │
│  OpenBankingAdapter         S3Adapter               RedisEventBusAdapter│
│                             GCSAdapter                                  │
│                                                                         │
└─────────────────────────────────────────────────────────────────────────┘
```

### CQRS + Event Sourcing Flow

```
User Action
    │
    ▼
Command (e.g. CreateJournalEntryCommand)
    │
    ▼
Command Handler → validates → loads Aggregate from Event Store
    │
    ▼
Domain Aggregate → applies business rules → emits Domain Events
    │
    ├──► Event Store (PostgreSQL) ──► Audit Log (human-readable)
    │
    └──► Event Bus (Redis/Celery) ──► Read Model Projections
                                            │
                                     ┌──────▼──────┐
                                     │ Read DB      │
                                     │ (Optimised   │
                                     │  for queries)│
                                     └──────────────┘
                                            │
                                     Query Handlers ──► API Response
```

-----

## Tech Stack

### Backend (Python)

|Component      |Technology                             |Rationale                                             |
|---------------|---------------------------------------|------------------------------------------------------|
|Web Framework  |**FastAPI 0.115+**                     |Async-first, automatic OpenAPI docs, WebSocket support|
|ORM            |**SQLAlchemy 2.0 + Alembic**           |Async sessions, multi-DB adapter support              |
|Task Queue     |**Celery + Redis**                     |Background AI pipelines, scheduled tax reminders      |
|Event Bus      |**Redis Streams**                      |Lightweight event bus for domain event propagation    |
|AI/LLM         |**Anthropic Claude API** (tool-calling)|Financial tool-calling pipelines, NL querying         |
|Double-Entry   |**python-accounting**                  |IFRS/GAAP-compliant, multi-entity, tamper-evident     |
|Data Validation|**Pydantic v2**                        |Schema validation for all financial DTOs              |
|Auth           |**FastAPI-Users + PyJWT**              |JWT + refresh tokens, RBAC middleware                 |
|Testing        |**pytest + pytest-asyncio**            |Unit, integration, and domain tests                   |
|Observability  |**structlog + OpenTelemetry**          |Structured JSON logging, trace propagation            |

### Frontend (TypeScript)

|Component   |Technology                          |Rationale                                        |
|------------|------------------------------------|-------------------------------------------------|
|Framework   |**Vite + React 18 (React Router)** |Fast HMR, SPA with client-side routing           |
|Language    |**TypeScript 5**                    |Type safety for financial data structures        |
|UI Library  |**shadcn/ui + Tailwind CSS**        |Accessible, themeable components                 |
|State       |**Zustand + React Query (TanStack)**|Server state + local UI state separation         |
|Real-time   |**Yjs + HocusPocus + Socket.io**    |CRDT-based conflict-free collaborative editing   |
|Charts      |**Recharts + D3.js**                |Financial charts, trend lines, P&L visualisations|
|Tables      |**TanStack Table v8**               |Virtualised ledger tables, sorting, filtering    |
|Forms       |**React Hook Form + Zod**           |Type-safe financial form validation              |
|PDF Export  |**React-PDF**                       |In-browser financial statement generation        |
|Excel Export|**SheetJS (xlsx)**                  |Ledger and report exports                        |

### Infrastructure

|Component    |Technology                                       |
|-------------|-------------------------------------------------|
|Container    |Docker + Docker Compose                          |
|Local DB     |SQLite (dev) → PostgreSQL 16 (prod)              |
|Cloud DB     |Supabase / AWS RDS (via adapter)                 |
|Cache        |Redis 7                                          |
|File Storage |Local FS / S3 / GCS (via adapter)                |
|Reverse Proxy|Nginx                                            |
|CI/CD        |GitHub Actions                                   |
|Secrets      |python-dotenv / AWS Secrets Manager (via adapter)|

-----

## Project Structure

```
ledgermind/
│
├── backend/                          # Python / FastAPI
│   ├── src/
│   │   ├── domain/                   # Pure domain — NO infrastructure imports
│   │   │   ├── ledger/
│   │   │   │   ├── aggregates.py     # LedgerAggregate, JournalEntryAggregate
│   │   │   │   ├── value_objects.py  # Money, AccountCode, FiscalPeriod
│   │   │   │   ├── events.py         # JournalEntryCreated, TransactionPosted
│   │   │   │   ├── commands.py       # CreateJournalEntry, VoidTransaction
│   │   │   │   └── services.py       # DoubleEntryService, BalanceCalculator
│   │   │   ├── payroll/
│   │   │   ├── invoicing/
│   │   │   ├── inventory/
│   │   │   ├── reconciliation/
│   │   │   └── reporting/
│   │   │
│   │   ├── application/              # Use cases / orchestration
│   │   │   ├── commands/             # Command handlers (write side)
│   │   │   ├── queries/              # Query handlers (read side)
│   │   │   ├── ports/                # Abstract interfaces (the "ports")
│   │   │   │   ├── database_port.py
│   │   │   │   ├── tax_compliance_port.py
│   │   │   │   ├── bank_integration_port.py
│   │   │   │   ├── llm_port.py
│   │   │   │   ├── event_store_port.py
│   │   │   │   └── storage_port.py
│   │   │   └── services/             # Application-level services
│   │   │       ├── ai_copilot_service.py
│   │   │       └── pipeline_service.py
│   │   │
│   │   ├── infrastructure/           # Adapters implementing ports
│   │   │   ├── database/
│   │   │   │   ├── sqlite_adapter.py
│   │   │   │   ├── postgres_adapter.py
│   │   │   │   └── supabase_adapter.py
│   │   │   ├── tax/
│   │   │   │   ├── us_irs_adapter.py
│   │   │   │   ├── uk_hmrc_adapter.py
│   │   │   │   ├── eu_vat_adapter.py
│   │   │   │   ├── india_gst_adapter.py
│   │   │   │   └── australia_ato_adapter.py
│   │   │   ├── bank/
│   │   │   │   └── plaid_adapter.py
│   │   │   ├── llm/
│   │   │   │   ├── anthropic_adapter.py
│   │   │   │   └── openai_adapter.py
│   │   │   ├── event_store/
│   │   │   │   └── postgres_event_store.py
│   │   │   └── storage/
│   │   │       ├── local_storage_adapter.py
│   │   │       └── s3_adapter.py
│   │   │
│   │   ├── api/                      # FastAPI routers (driving adapters)
│   │   │   ├── v1/
│   │   │   │   ├── ledger.py
│   │   │   │   ├── payroll.py
│   │   │   │   ├── invoicing.py
│   │   │   │   ├── reconciliation.py
│   │   │   │   ├── reports.py
│   │   │   │   ├── copilot.py
│   │   │   │   └── auth.py
│   │   │   └── websocket/
│   │   │       └── collaboration.py
│   │   │
│   │   ├── workers/                  # Celery tasks
│   │   │   ├── ai_pipeline.py        # Transaction cleaning, categorisation
│   │   │   ├── tax_scheduler.py      # Compliance deadline reminders
│   │   │   └── bank_sync.py          # Plaid webhook processor
│   │   │
│   │   └── config/
│   │       ├── settings.py           # Pydantic settings — reads .env
│   │       └── adapter_registry.py   # Wires ports to adapters at startup
│   │
│   ├── tests/
│   ├── alembic/                      # DB migrations
│   ├── pyproject.toml
│   └── Dockerfile
│
├── frontend/                         # Vite + React / TypeScript
│   ├── src/
│   │   ├── pages/                    # Page components (React Router)
│   │   │   ├── LoginPage.tsx
│   │   │   ├── RegisterPage.tsx
│   │   │   ├── DashboardPage.tsx
│   │   │   ├── LedgerPage.tsx
│   │   │   ├── InvoicesPage.tsx
│   │   │   ├── PayrollPage.tsx
│   │   │   ├── InventoryPage.tsx
│   │   │   ├── ReconciliationPage.tsx
│   │   │   ├── ReportsPage.tsx
│   │   │   └── CopilotPage.tsx
│   │   │
│   │   ├── components/
│   │   │   ├── simple-mode/          # Guided, AI-heavy UI components
│   │   │   │   ├── GuidedOnboarding.tsx
│   │   │   │   ├── AIAssistant.tsx
│   │   │   │   ├── SmartTransactionCard.tsx
│   │   │   │   ├── HealthDashboard.tsx
│   │   │   │   └── SimpleInvoiceForm.tsx
│   │   │   ├── pro-mode/             # Dense, data-rich components
│   │   │   │   ├── LedgerTable.tsx
│   │   │   │   ├── JournalEntryForm.tsx
│   │   │   │   ├── TrialBalance.tsx
│   │   │   │   ├── AuditTrailDrawer.tsx
│   │   │   │   └── TaxReportBuilder.tsx
│   │   │   └── shared/
│   │   │       ├── AppShell.tsx
│   │   │       ├── ModeToggle.tsx
│   │   │       ├── EntitySwitcher.tsx
│   │   │       ├── CopilotPanel.tsx
│   │   │       ├── FinancialChart.tsx
│   │   │       └── ComplianceCalendar.tsx
│   │   │
│   │   ├── lib/
│   │   │   ├── api/                  # Typed API client with JWT auto-refresh
│   │   │   ├── collaboration/        # Yjs + HocusPocus setup
│   │   │   ├── stores/               # Zustand stores (auth, mode)
│   │   │   └── hooks/                # React Query hooks
│   │   │
│   │   ├── types/                    # Shared TypeScript financial types
│   │   ├── App.tsx                   # Root app with React Router routes
│   │   └── main.tsx                  # Vite entry point
│   │
│   ├── index.html                    # Vite HTML entry
│   ├── vite.config.ts
│   ├── tailwind.config.js
│   ├── package.json
│   └── Dockerfile
│
├── docker-compose.yml                # Full local dev stack
├── docker-compose.prod.yml           # Production overrides
├── nginx.conf
├── .env.example
└── README.md
```

-----

## Modules

### 1. General Ledger & Chart of Accounts

The core of LedgerMind is a **double-entry bookkeeping engine** built on top of `python-accounting`.

- Hierarchical Chart of Accounts (5-level: Assets, Liabilities, Equity, Revenue, Expenses)
- Journal entry creation with debit/credit validation (books always balance)
- Multi-currency support with exchange rate management
- Real-time trial balance, adjusted and unadjusted
- Period close and lock with reversal entries
- IFRS and US GAAP compliant report generation

### 2. Accounts Payable & Receivable

- Full invoice lifecycle: Draft → Sent → Partial Payment → Paid → Overdue → Written Off
- Automated aging schedules (Current, 31–60, 61–90, 90+ days)
- Credit/debit note management linked to original invoices
- Recurring invoice templates with AI-suggested frequency detection
- Supplier and client statement generation
- Overdue payment alerts with configurable escalation rules

### 3. Payroll Processing

- Employee profiles with tax file numbers, salary structures, and benefit allocations
- Multi-jurisdiction payroll: PAYG (AU), PAYE (UK), TDS (IN), federal/state withholding (US)
- Single Touch Payroll (STP) ready for Australia via ATO adapter
- Payslip PDF generation
- Superannuation / pension contribution tracking
- Payroll journal auto-generation (salary expense, liability, bank)

### 4. Inventory & Asset Tracking

- Product/SKU management with cost basis
- Perpetual inventory system with FIFO and weighted-average cost flow assumptions
- Fixed asset register with straight-line and declining balance depreciation
- Asset disposal and impairment entries auto-generated
- Inventory valuation reports linked to P&L

### 5. Bank Reconciliation (Plaid)

- Plaid Link integration for OAuth bank account connection
- Webhook-driven real-time transaction import
- AI-assisted transaction matching and categorisation
- One-click reconciliation with suggested journal entry pairings
- Unreconciled transaction queue with aging
- Multi-bank, multi-currency reconciliation

### 6. Financial Statements

All statements generated from the live event-sourced ledger:

- **Income Statement (P&L)** — by period, entity, cost centre, or project
- **Balance Sheet** — at any point in time (replayable from events)
- **Cash Flow Statement** — direct and indirect method
- **Trial Balance** — adjusted and unadjusted
- **Custom Reports** — saved report builder with filter, group, and compare logic
- Export to PDF (React-PDF), Excel (SheetJS), and CSV

-----

## AI Copilot

The AI Copilot is powered by the **Claude API with tool-calling**, running as an application service behind the `LLMPort`.

### Tool-Calling Architecture

```python
# Example: CopilotService dispatches structured financial tool calls
COPILOT_TOOLS = [
    {
        "name": "create_journal_entry",
        "description": "Create a double-entry journal entry",
        "input_schema": { ... }
    },
    {
        "name": "categorise_transaction",
        "description": "Assign a COA account to a raw bank transaction",
        "input_schema": { ... }
    },
    {
        "name": "generate_tax_report",
        "description": "Prepare a tax report for human review",
        "input_schema": { ... }
    },
    {
        "name": "query_ledger",
        "description": "Run a financial query and return structured data",
        "input_schema": { ... }
    },
    {
        "name": "flag_anomaly",
        "description": "Flag a suspicious transaction for review",
        "input_schema": { ... }
    }
]
```

### AI Pipeline (Celery)

```
Raw Bank Transactions (Plaid Webhook)
        │
        ▼
[AI Pipeline Worker]
        │
        ├── Step 1: Deduplication & normalisation
        ├── Step 2: LLM categorisation (COA assignment)
        ├── Step 3: Anomaly scoring (statistical + LLM)
        ├── Step 4: Journal entry suggestion
        └── Step 5: Human approval queue (if score > threshold)
                │
                ▼
        User approves / edits / rejects
                │
                ▼
        Command dispatched → Event stored → Ledger updated
```

### Natural Language Querying

Users in Simple Mode can type plain English queries against their financial data:

> “Show me all expenses over £500 from last quarter that aren’t categorised”  
> “What’s our runway if revenue stays flat?”  
> “Generate a summary of this month’s cash position for my accountant”

The Copilot translates these to structured `QueryLedger` commands, executes them, and renders the result in both chart and narrative form.

### Fraud & Anomaly Detection

- Statistical baselines computed per merchant, category, and amount range
- LLM reasoning applied to flagged outliers for context-aware explanations
- Duplicate transaction detection with configurable sensitivity
- Round-number bias detection (common indicator of fraudulent invoices)
- Unusual timing patterns (transactions at odd hours, weekends, etc.)

-----

## Compliance Adapters

Each country adapter implements the `TaxCompliancePort` interface:

```python
class TaxCompliancePort(ABC):
    @abstractmethod
    def calculate_tax(self, transaction: Transaction) -> TaxResult: ...

    @abstractmethod
    def generate_report(self, period: FiscalPeriod) -> TaxReport: ...

    @abstractmethod
    def validate_filing(self, report: TaxReport) -> ValidationResult: ...

    @abstractmethod
    def get_deadlines(self, org: Organisation) -> list[ComplianceDeadline]: ...
```

### Adapter Coverage

|Country        |Standard    |Key Rules Implemented                                                                              |
|---------------|------------|---------------------------------------------------------------------------------------------------|
|🇺🇸 **USA**      |IRS / GAAP  |Federal income tax brackets, FICA, state withholding, 1099/W2 generation, quarterly estimated taxes|
|🇬🇧 **UK**       |HMRC / MTD  |VAT returns (Making Tax Digital), PAYE, Corporation Tax, Self Assessment, MTD API-ready submissions|
|🇪🇺 **EU**       |VAT / IFRS  |EU VAT with reverse charge, OSS returns, IFRS financial reporting standards                        |
|🇮🇳 **India**    |GST / IT Act|CGST/SGST/IGST split calculations, TDS deduction matrix, ITR-6 prep, GSTR-1/3B generation          |
|🇦🇺 **Australia**|ATO / AASB  |BAS (monthly/quarterly/annual), PAYG withholding, Superannuation (11.5% SG), STP Phase 2, FBT, TPAR|

### Plugging in a New Country

Creating a new compliance adapter takes one file and a registration line:

```python
# infrastructure/tax/canada_cra_adapter.py
class CanadaCRAAdapter(TaxCompliancePort):
    def calculate_tax(self, transaction): ...
    def generate_report(self, period): ...
    ...

# config/adapter_registry.py
TAX_ADAPTER = {
    "CA": CanadaCRAAdapter,
    ...
}
```

-----

## Permissioning System

LedgerMind uses a **Multi-Tenant Org Hierarchy** with RBAC at every level and **Row-Level Security (RLS)** enforced at the database layer.

### Hierarchy

```
Organisation (Tenant)
    └── Legal Entities (Companies, Trusts, etc.)
            └── Teams (Finance, Payroll, Reporting, etc.)
                    └── Users
                            └── Roles (per team)
```

### Roles

|Role                  |Scope       |Permissions                                        |
|----------------------|------------|---------------------------------------------------|
|`org:owner`           |Organisation|Full access, billing, user management              |
|`org:admin`           |Organisation|All entities, all teams, no billing                |
|`entity:controller`   |Legal Entity|Full accounting access for one entity              |
|`team:accountant`     |Team        |Read/write ledger, invoices, reports for team scope|
|`team:payroll_officer`|Team        |Read/write payroll only                            |
|`team:viewer`         |Team        |Read-only access to assigned modules               |
|`copilot:approver`    |Entity/Team |Approve AI-suggested transactions                  |
|`audit:reader`        |Entity      |Read-only access to event log and audit trail      |

### Enforcement Layers

1. **JWT claims** carry `org_id`, `entity_ids[]`, `team_id`, `roles[]`
1. **FastAPI dependency injection** validates role on every endpoint
1. **SQLAlchemy query filters** append `WHERE entity_id = ?` automatically
1. **PostgreSQL RLS policies** as a final defence (double enforcement)
1. **Event store** records `actor_id` + `actor_role` on every event

### Permission Check Flow

```
Request arrives with Bearer token
        │
        ▼
JWT decoded → claims extracted (org_id, roles, entity_ids)
        │
        ▼
RoutePermission dependency checks role requirement
        │
        ▼
ResourceOwnershipGuard checks entity_id belongs to user's scope
        │
        ▼
SQLAlchemy session applies entity_id filter automatically
        │
        ▼
PostgreSQL RLS policy enforces at storage layer
```

-----

## Database Adapters

LedgerMind ships three database adapters out of the box. Switching is a single env-var change.

```bash
# .env
DATABASE_ADAPTER=sqlite        # Local dev, single-user
DATABASE_ADAPTER=postgres      # Self-hosted production
DATABASE_ADAPTER=supabase      # Cloud SaaS / managed
```

|Adapter            |Use Case                            |Notes                                       |
|-------------------|------------------------------------|--------------------------------------------|
|`SQLiteAdapter`    |Local dev, offline-first single user|Uses aiosqlite, no extra infra needed       |
|`PostgreSQLAdapter`|Self-hosted, team use               |Full RLS support, pgvector for AI embeddings|
|`SupabaseAdapter`  |Cloud SaaS multi-tenant             |Built on Postgres, adds auth + realtime     |
|`AWSRDSAdapter`    |Enterprise cloud                    |RDS PostgreSQL with IAM auth                |

The `DatabasePort` interface ensures the domain never imports any of these directly:

```python
class DatabasePort(ABC):
    @abstractmethod
    async def get_session(self) -> AsyncSession: ...

    @abstractmethod
    async def run_migration(self) -> None: ...
```

-----

## Real-Time Collaboration

Multiple users can work on the same ledger simultaneously using **Yjs CRDT** sync over WebSockets.

### Architecture

```
User A (Browser)                User B (Browser)
    │                               │
    │  Yjs Doc mutations            │  Yjs Doc mutations
    ▼                               ▼
Socket.io / WebSocket ──────► HocusPocus Server (Node.js sidecar)
                                    │
                            Yjs document state
                                    │
                         Persist to PostgreSQL
                         on document idle (debounced)
```

### Conflict Resolution

Yjs uses **CRDT (Conflict-free Replicated Data Type)** semantics. For financial data:

- Text fields: last-write-wins with merge
- Numeric fields (amounts): operations are intent-preserving (increment/decrement, not absolute set)
- Locked records (posted journal entries): read-only — conflicts impossible
- Approval gates: only one approver can act; optimistic lock via event store version

### Presence Indicators

- Live user cursors on shared tables and forms
- “Editing” badge on rows currently being modified by another user
- Change attribution: every collaborative edit tagged with user identity

-----

## Event Sourcing & Audit Trail

Every state change in LedgerMind is stored as an immutable event. The current state is always a projection of these events.

### Event Store Schema

```sql
CREATE TABLE domain_events (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    aggregate_id    UUID NOT NULL,
    aggregate_type  VARCHAR(100) NOT NULL,
    event_type      VARCHAR(100) NOT NULL,
    event_version   INTEGER NOT NULL,
    payload         JSONB NOT NULL,
    metadata        JSONB NOT NULL,   -- actor_id, actor_role, org_id, entity_id, ip, user_agent
    occurred_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    causation_id    UUID,             -- command that caused this event
    correlation_id  UUID              -- request/session trace
);

CREATE INDEX ON domain_events (aggregate_id, event_version);
CREATE INDEX ON domain_events (aggregate_type, occurred_at);
```

### What Gets Logged

Every event includes:

- **What** changed (field name, old value, new value)
- **Who** made the change (user ID, role, IP address)
- **When** it happened (nanosecond-precision UTC timestamp)
- **Why** (command that triggered it, with correlation ID)
- **Approval chain** (if AI-suggested, records both AI proposal and human approval)

### Audit Trail UI

- Filterable timeline view of all events per aggregate
- Side-by-side diff viewer for any two versions of a document
- Full replay: reconstruct ledger state at any point in time
- Export to tamper-evident PDF with cryptographic hash chain
- Regulator-friendly export formats for SOC 2 / GDPR / ASIC audit requests

-----

## Dual UX: Simple vs Pro Mode

Every user has a `preferred_mode` preference (`simple` | `pro`) that persists to their profile.

### Simple Mode (Non-technical users)

- Conversational AI assistant as the primary entry point
- Wizard-driven flows for common tasks (record a sale, pay a bill, prepare tax)
- Plain English explanations of every financial concept
- AI auto-completes forms and suggests account categorisations
- Colour-coded health indicators (cash flow, overdue invoices, tax deadlines)
- Mobile-optimised layout
- Jargon-free labels (“Money I’m owed” instead of “Accounts Receivable”)

### Pro Mode (Accountants / CFOs)

- Full double-entry journal entry interface
- Raw ledger tables with inline editing
- Advanced filter/sort/group on all data sets
- CQRS query builder for custom financial reports
- Direct tax adapter configuration and rule overrides
- Event log and audit trail access
- Batch operations on transactions
- API key management for integrations
- Keyboard shortcuts throughout

### Mode Toggle

The toggle is a single button in the nav bar. Switching modes never loses data or context — it only changes the UI rendering layer. Both modes share the same underlying domain model and APIs.

-----

## Getting Started

### Prerequisites

- Python 3.12+
- [uv](https://docs.astral.sh/uv/) 0.11+
- [Bun](https://bun.sh/) 1.3+
- Docker & Docker Compose
- PostgreSQL 16+ running locally on your machine (host)

### Quick Start (Docker)

```bash
# Clone the repository
git clone https://github.com/your-org/ledgermind.git
cd ledgermind

# Copy environment config
cp .env.example .env
# Edit .env — minimum required: ANTHROPIC_API_KEY, PLAID_CLIENT_ID, PLAID_SECRET

# Ensure local Postgres has this DB/user (or update DATABASE_URL):
# database: ledgermind, user: ledger, password: ledger
# If DB/user do not exist yet, backend can auto-create them and run migrations
# using DATABASE_ADMIN_URL (or POSTGRES_SUPERUSER/POSTGRES_SUPERUSER_PASSWORD).

# Start the app stack (backend, frontend, redis, celery, hocuspocus)
docker-compose up --build

# API:      http://jae.local:9091
# Frontend: http://jae.local:3060
# API Docs: http://jae.local:9091/docs
```

### Manual Setup

```bash
# Backend
cd backend
uv sync --extra dev
uv run uvicorn src.main:app --reload --port 9091

# Frontend (separate terminal)
cd frontend
bun install --frozen-lockfile
bun run dev

# Validation
uv run pytest tests -q
bun run test
bun run test:e2e
```

-----

## Environment Variables

```bash
# === Core ===
APP_ENV=development               # development | production
SECRET_KEY=your-secret-key-here
ALLOWED_ORIGINS=http://jae.local:3060

# === Database ===
DATABASE_ADAPTER=postgres         # sqlite | postgres | supabase | aws_rds
DATABASE_URL=postgresql+asyncpg://ledger:ledger@host.docker.internal:5432/ledgermind
DATABASE_ADMIN_URL=postgresql+psycopg://postgres:your_admin_password@host.docker.internal:5432/postgres
POSTGRES_SUPERUSER=postgres
POSTGRES_SUPERUSER_PASSWORD=your_admin_password

# === AI/LLM ===
LLM_ADAPTER=anthropic             # anthropic | openai | local
ANTHROPIC_API_KEY=sk-ant-...
ANTHROPIC_MODEL=claude-sonnet-4-20250514

# === Bank Integration ===
BANK_ADAPTER=plaid
PLAID_CLIENT_ID=your-plaid-client-id
PLAID_SECRET=your-plaid-secret
PLAID_ENV=sandbox                 # sandbox | development | production

# === Task Queue ===
REDIS_URL=redis://jae.local:6379/0
CELERY_BROKER_URL=redis://jae.local:6379/1

# === Tax Compliance (set active adapter per org at runtime) ===
DEFAULT_TAX_ADAPTER=us_irs        # us_irs | uk_hmrc | eu_vat | india_gst | australia_ato

# === Storage ===
STORAGE_ADAPTER=local             # local | s3 | gcs
# AWS_S3_BUCKET=ledgermind-docs
# AWS_ACCESS_KEY_ID=...
# AWS_SECRET_ACCESS_KEY=...

# === Auth ===
JWT_SECRET=your-jwt-secret
JWT_EXPIRY_MINUTES=60
REFRESH_TOKEN_EXPIRY_DAYS=30
```

-----

## API Reference

The full OpenAPI spec is auto-generated by FastAPI and available at `/docs` (Swagger) and `/redoc`.

### Key Endpoint Groups

|Prefix                               |Description                                      |
|-------------------------------------|-------------------------------------------------|
|`POST /api/v1/auth/...`              |Registration, login, token refresh, MFA          |
|`GET/POST /api/v1/ledger/...`        |Chart of accounts, journal entries, trial balance|
|`GET/POST /api/v1/invoices/...`      |AP/AR invoice lifecycle                          |
|`GET/POST /api/v1/payroll/...`       |Employee management, payroll runs, payslips      |
|`GET/POST /api/v1/inventory/...`     |Products, assets, depreciation                   |
|`GET/POST /api/v1/reconciliation/...`|Bank accounts, transaction matching              |
|`GET /api/v1/reports/...`            |P&L, Balance Sheet, Cash Flow, custom            |
|`POST /api/v1/copilot/...`           |AI chat, pipeline triggers, approval queue       |
|`GET /api/v1/audit/...`              |Event log, replay, diff viewer                   |
|`WS /ws/collaborate/{document_id}`   |Real-time Yjs collaboration socket               |

-----

## Contributing

Contributions are welcome. See <CONTRIBUTING.md> for the development workflow, coding standards, and how to add a new country compliance adapter.

### Adding a Country Adapter (Quick Guide)

1. Create `backend/src/infrastructure/tax/{country_code}_adapter.py`
1. Implement all methods of `TaxCompliancePort`
1. Register in `config/adapter_registry.py`
1. Add rule tests in `tests/infrastructure/tax/test_{country_code}_adapter.py`
1. Document the rules in `docs/compliance/{country_code}.md`

-----

## Roadmap

### v1.0 (Current Scope)

- [x] Hexagonal architecture scaffold
- [x] Working auth, ledger, trial balance, and audit core slice
- [x] Runtime-complete invoices, payroll, inventory, reconciliation, and copilot workflows
- [x] Real collaboration server wiring for draft forms via Yjs + HocusPocus
- [x] Worker task implementations for AI suggestions, bank sync, and tax deadline checks
- [x] Simple / Pro Mode toggle
- [ ] Remaining CQRS + event-sourcing coverage across all business modules
- [ ] AI Copilot backend workflows
- [ ] Production-grade external integration hardening beyond sandbox/demo implementations
- [ ] Production-grade multi-tenant RLS enforcement across all read models
- [ ] Full adapter parity for all planned integrations

### v1.1

- [ ] Mobile app (React Native, shared domain logic)
- [ ] Canada (CRA) compliance adapter
- [ ] OCR receipt scanning (document → journal entry)
- [ ] Multi-currency auto-revaluation
- [ ] Budget vs Actuals module

### v2.0

- [x] Open Banking (non-Plaid) adapter for UK/EU/AU
- [x] ERP integrations (Xero, QuickBooks import/sync)
- [x] AI-powered M&A due diligence mode
- [x] Blockchain-anchored audit trail (optional)
- [x] White-label / embeddable mode for accounting firms
- [x] Frontend migrated from Next.js to Vite + React
- [ ] Runtime-complete Open Banking, ERP, and blockchain audit integrations

-----

## License

PROPRIETARY

-----

> Built with ❤️ for accountants who deserve better tools, and business owners who deserve to understand their finances.
