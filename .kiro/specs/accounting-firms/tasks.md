# Tasks: accounting firms

- [x] 0. ADR-0018, requirements and design (owner decisions of 2026-12-25)
- [ ] 1. Workspace named on every request
  - [x] 1.1 Mobile restores the active workspace at boot and holds the app until it is known (5.3)
  - [ ] 1.2 Finance and Copilot REST routes refuse an unnamed workspace from a person in several (5.2)
  - [ ] 1.3 `/auth/tenants` gives role and status and hides suspended workspaces (done); firm is added with task 2 (5.1)
- [ ] 2. Catalog migration: firms, members, links, clients, summary, `firm_id` on memberships
- [ ] 3. Firms and people: create, member links, roles, removal (1.x)
- [ ] 4. Clients: client links, attach, create for a firm, ceiling change, end (2.x)
- [ ] 5. Assignments with the ceiling rule (3.x); Property 1, Property 2
- [ ] 6. Client list and summary lane (4.1 to 4.4, 4.6); Property 3
- [ ] 7. Cross-client inbox (4.5); Property 4
- [ ] 8. Web: Clients, inbox, team, attach page, Settings card, switcher search (6.x)
- [ ] 9. Mobile: Clients, inbox, switcher search (6.x)
- [ ] 10. Verification: core and container suites, clippy, web and mobile checks, walkthrough at 375 and 1280 px in both themes

## Progress log

- 2026-12-25: task 0 written.
- 2026-12-25: task 1.1 done (`apps/mobile/src/lib/workspace.ts`, `src/components/workspace-gate.tsx`; `__tests__/workspace.test.ts`, `__tests__/workspace-gate.test.tsx`). The three cold-start cases fail on the old code. Mobile suite 61 files, 416 tests passed; `tsc` clean.
- 2026-12-25: task 1.3, role and status: `auth::workspace_memberships` behind `GET /auth/tenants`, proved in `tests/workspace_defaults_db.rs`.
- 2026-12-25: Stage 1 defects fixed beside this spec: a deactivated account is refused by the AI relay and the checkout link (`auth::ensure_account_active`, `tests-container/tests/relay.rs`); the Accountant (CA) role's default scopes let it draft (`workspaces/members.rs`); a new workspace is enrolled with the platform's worker, with `core-worker --enrol-existing` for older ones (`identity::enrol_service_principal`, `tests/workspace_defaults_db.rs`). Existing CA members keep the scopes they were given.
