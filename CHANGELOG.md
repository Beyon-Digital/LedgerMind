# Changelog

All notable changes to this project will be documented in this file.

The format is based on "Keep a Changelog" and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added
- Living development progress tracker aligned to `PROMPT.md` build sequence and `README.md` roadmap.
- Initial LedgerMind full-stack scaffold added (backend, frontend, docker, and baseline tests).
- **v2.0 backend components:** Open Banking adapters (UK OBIE, EU PSD2, AU CDR), ERP integration adapters (Xero, QuickBooks), blockchain-anchored audit trail adapter, AI-powered M&A due diligence service, white-label/embeddable mode configuration.
- **v2.0 application ports:** `OpenBankingPort`, `ERPIntegrationPort`, `AuditAnchorPort`.
- Full frontend component library: Simple Mode (GuidedOnboarding, AIAssistant, SmartTransactionCard, HealthDashboard, SimpleInvoiceForm), Pro Mode (LedgerTable, JournalEntryForm, TrialBalance, AuditTrailDrawer, TaxReportBuilder), Shared (AppShell, ModeToggle, EntitySwitcher, CopilotPanel, FinancialChart, ComplianceCalendar).
- Typed API client with JWT auto-refresh, Zustand stores (auth, mode), TanStack React Query hooks, Yjs collaboration provider.
- All page components: Login, Register, Dashboard, Ledger, Invoices, Payroll, Inventory, Reconciliation, Reports, Copilot.
- Comprehensive `.env.example` with all v1.0 and v2.0 environment variables.
- Multi-stage Dockerfile for frontend (dev/build/prod targets).

### Changed
- **Frontend migrated from Next.js to Vite + React + React Router.** Replaced Next.js App Router with Vite 6, React 18, React Router 6, Tailwind CSS 3, Zustand 5, and TanStack React Query 5.
- Documented current implementation status to support session-to-session continuity.
- Updated development progress snapshot to reflect newly scaffolded application modules.
- Implemented next-phase domain behavior for invoicing, payroll, inventory FIFO costing, and reconciliation matching.
- Updated `docker-compose.yml` and `docker-compose.prod.yml` with full service definitions (backend, frontend, hocuspocus, postgres, redis, celery, celery-beat, nginx).
- Updated `README.md` and `PROMPT.md` to reflect Vite + React frontend and v2.0 component status.
- Replaced placeholder auth/ledger/audit runtime paths with a working persisted core slice and connected frontend auth/dashboard/ledger flows to live APIs.
- Replaced scaffold-only invoices, payroll, inventory, reconciliation, copilot, collaboration, and worker paths with live runtime flows backed by persistence and API integration.

### Fixed
- Corrected README roadmap language to distinguish implemented runtime functionality from scaffolding.
- Filled the previously missing HocusPocus service directory so the Docker collaboration service now has real server code to run.

### Development Progress Snapshot (2026-03-18)

#### PROMPT.md Build Sequence Status

- [x] Step 1 — Project Scaffold
- [x] Step 2 — Domain Layer
- [x] Step 3 — Application Layer (Ports)
- [x] Step 4 — Application Layer (Command & Query Handlers)
- [x] Step 5 — Infrastructure Adapters
- [x] Step 6 — FastAPI Routers
- [x] Step 7 — Celery Workers
- [x] Step 8 — Configuration & Adapter Registry
- [x] Step 9 — Database Migrations (Alembic)
- [x] Step 10 — Frontend (Vite + React / TypeScript)
- [x] Step 11 — Docker Compose
- [x] Step 12 — Tests

#### README.md Roadmap Status

- v1.0 scope is fully scaffolded with domain aggregates, application handlers, infrastructure adapters, API routers, and frontend components.
- v1.1 remains planned (mobile app, Canada CRA adapter, OCR scanning, multi-currency revaluation, Budget vs Actuals).
- v2.0 components scaffolded: Open Banking adapters, ERP integrations, M&A due diligence, blockchain audit trail, white-label mode, Vite migration.

## [0.1.0] - 2026-03-17

### Added
- Initial release.
