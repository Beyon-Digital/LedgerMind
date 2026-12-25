# Tasks: accounting firms

- [x] 0. ADR-0018, requirements and design (owner decisions of 2026-12-25)
- [x] 1. Workspace named on every request
  - [x] 1.1 Mobile restores the active workspace at boot and holds the app until it is known (5.3)
  - [x] 1.2 Finance and Copilot REST routes refuse an unnamed workspace from a person in several (5.2)
  - [x] 1.3 `/auth/tenants` gives role, status and firm and hides suspended workspaces (5.1)
- [x] 2. Catalog migration: firms, members, links, clients, summary, `firm_id` on memberships
- [x] 3. Firms and people: create, member links, roles, removal (1.x)
- [x] 4. Clients: client links, attach, create for a firm, ceiling change, end (2.x)
- [x] 5. Assignments with the ceiling rule (3.x); Property 1, Property 2
- [x] 6. Client list (Property 3) and summary lane (Property 5) (4.1 to 4.4, 4.6)
- [ ] 7. Cross-client inbox (4.5); Property 4 (written; not yet compiled or run, see the log)
- [ ] 8. Web: Clients, team, attach page, join page, Settings card and switcher search are done; the cross-client inbox waits on task 7 (6.x)
- [ ] 9. Mobile: Clients, Join a firm and switcher search are done; the cross-client inbox waits on task 7 (6.x)
- [ ] 10. Verification: core and container suites, clippy, web and mobile checks, walkthrough at 375 and 1280 px in both themes

## Progress log

- 2026-12-25: task 0 written.
- 2026-12-25: task 1.1 done (`apps/mobile/src/lib/workspace.ts`, `src/components/workspace-gate.tsx`; `__tests__/workspace.test.ts`, `__tests__/workspace-gate.test.tsx`). The three cold-start cases fail on the old code. Mobile suite 61 files, 416 tests passed; `tsc` clean.
- 2026-12-25: task 1.3, role and status: `auth::workspace_memberships` behind `GET /auth/tenants`, proved in `tests/workspace_defaults_db.rs`.
- 2026-12-25: Stage 1 defects fixed beside this spec: a deactivated account is refused by the AI relay and the checkout link (`auth::ensure_account_active`, `tests-container/tests/relay.rs`); the Accountant (CA) role's default scopes let it draft (`workspaces/members.rs`); a new workspace is enrolled with the platform's worker, with `core-worker --enrol-existing` for older ones (`identity::enrol_service_principal`, `tests/workspace_defaults_db.rs`). Existing CA members keep the scopes they were given.
- 2026-12-25: the web app had the same gap as mobile after a page load; fixed the same way (`lib/active-workspace.ts` `hydrateWorkspace`, `features/workspace/WorkspaceGate.tsx`), and a workspace switch no longer cancels the membership fetch that found it. Web suite 164 files, 1,833 tests.
- 2026-12-25: task 1.2 done: `auth::resolve_external_tenant_context_named` behind `api::tenant_context` answers 403 `workspace_required` (the design said 400; `AuthError` has no such variant and 403 needs no new one). One open workspace, or a named one, is served as before; GraphQL keeps its fallback. Proved in `tests-container/tests/external_signin.rs`.
- 2026-12-25: switcher search, pins and recents (6.3) done on web: `features/workspace/WorkspacePicker.tsx`, `lib/workspace-order.ts`. Not yet looked at in a browser.
- 2026-12-25: tasks 2 to 5 and the client list of task 6 done: migration `m20261225_000016_accounting_firms`, `apps/core/src/firms/` (service and `/api/v2/firm/*` routes), `firm` on the workspace list. Property 1 is a unit proptest in `firms/mod.rs`; Properties 2 and 3 and a worked example are in `tests/accounting_firms_db.rs` (100 cases each, passed against Postgres 16). A direct invite that revives a membership a firm once held clears its `firm_id` (`workspaces/members.rs`). The HTTP layer is thin and not yet exercised by a test; the summary lane (task 6) and the cross-client inbox (task 7) are next; web and mobile screens are being built in parallel sessions.
- 2026-12-25: Web firm screens (`apps/web/src/features/firm/`: Clients, one
  client's people, Team, Attach, Join, the Firm card on Settings > Team), the
  shared client `packages/api-client/src/firm.ts`, and the Clients menu entry
  for firm members. Mobile: Clients, Join a firm, searchable switcher with pins
  and recents. Checks: web vitest 175 files / 1949 tests, api-client 157, mobile
  jest 68 suites / 499 tests, `tsc` and ESLint clean in all three. Seen in a
  browser and the iOS simulator on stand-in data only; not yet against a server
  with the firm routes. Open from the screens: a list of open links
  (`GET /firms/{firm}/links`), separate refusal codes for a dead client link and
  a workspace the caller does not own, defined `close_state` values, and a
  summary that carries more than one currency.
