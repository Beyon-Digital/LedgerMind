# Changelog

All notable changes to this project will be documented in this file.

The format is based on "Keep a Changelog" and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added
- Living development progress tracker aligned to `PROMPT.md` build sequence and `README.md` roadmap.
- Initial LedgerMind full-stack scaffold added (backend, frontend, docker, and baseline tests).

### Changed
- Documented current implementation status to support session-to-session continuity.
- Updated development progress snapshot to reflect newly scaffolded application modules.
- Implemented next-phase domain behavior for invoicing, payroll, inventory FIFO costing, and reconciliation matching.

### Fixed
- 

### Development Progress Snapshot (2026-03-17)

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
- [x] Step 10 — Frontend (Next.js / TypeScript)
- [x] Step 11 — Docker Compose
- [x] Step 12 — Tests

Current status: the repository now includes scaffolded backend and frontend applications with baseline domain, application, infrastructure, API, worker, configuration, container, and test files aligned to the build sequence.

#### README.md Roadmap Status (Implementation Reality)

- v1.0 scope is scaffolded, with next-phase domain state-machine and FIFO/reconciliation behavior now in progress.
- v1.1 and v2.0 remain planned and not started.

## [0.1.0] - 2026-03-17

### Added
- Initial release.
