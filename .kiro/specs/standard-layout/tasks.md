# Tasks: standard layout

- [x] 1. ADR-0014, requirements, design and API contract
- [x] 2. Server reads and commands B1–B9 with tests (1.7, 3.x, 4.x)
- [x] 3. Web shell: menu, "+ New", vocabulary, Inbox, Settings tabs, redirects (1.x, 2.3)
- [x] 4. Web Home, lists, banking review, expense, payments, contacts, search (2.x, 3.x, 4.x)
- [x] 5. Web: regroup crowded screens (Tax, document review, close, forecast, audit, contact record)
- [x] 6. Mobile: tabs, menu, Home, Inbox, lists, banking review, expense (1.x, 2.x, 4.x)
- [ ] 7. Verification: tests, lint, live walkthrough

## Progress log

- 2026-12-08: task 1 written; implementation started.
- 2026-12-08: task 2 done (B1-B9, Copilot screen names, tests/standard_layout_db.rs). Container suite clippy-clean but not run.
- 2026-12-08: tasks 3-6 done. Phone tabs are icon-only and "+ New" is a bottom sheet (owner direction). Walked through on the local preview with sample data.
- 2026-12-08: task 7 partly done: container suite, a device run of the mobile app and dialog-level checks are still open.
- 2026-12-08: requirement 5.1 done (finance/identity/defaults.rs, applied at provisioning and by a start-up sweep; tests/workspace_defaults_db.rs). Core suite 1285 passed with database tests on a private Postgres; core and container clippy clean; container suite not run.
