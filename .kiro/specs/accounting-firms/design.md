# Design: accounting firms

Decided with the owner on 2026-12-25. Requirements: `requirements.md`. Decision record: ADR-0018.

## Approaches considered

- **A firm table beside organisations, access as ordinary membership (chosen).** Authorization keeps one evaluation point; ending an attachment is one delete; consolidation's "same organisation" rule is untouched.
- Reuse `organizations` as the firm. Rejected: consolidation (`finance/consolidation/catalog.rs:36-60`) reads one organisation as one corporate group, and both apps already create one organisation per company.
- Resolve firm access at request time (firm role implies workspace access). Rejected: a second authorization path, and a partner would see every client's books without the client choosing a role.

## Data (catalog, `apps/core/migrations/global_catalog`, next revision after `m20261221_000015`)

| Table | Columns that matter |
|---|---|
| `firms` | `id`, `name`, `status` (ACTIVE, CLOSED), `created_by` |
| `firm_members` | `firm_id`, `user_id`, `firm_role` (PARTNER, MANAGER, STAFF), `status`; unique (`firm_id`, `user_id`) |
| `firm_links` | `firm_id`, `kind` (MEMBER, CLIENT), `token_hash`, `firm_role` (MEMBER only), `expires_at`, `used_at`, `revoked_at`, `created_by` |
| `firm_clients` | `firm_id`, `tenant_id`, `highest_role`, `status` (ACTIVE, ENDED), `attached_by`, `ended_by`, `created_by_firm`, `handed_over_at` (requirement 2.3.1); one ACTIVE row per (`firm_id`, `tenant_id`) |
| `firm_client_summary` | `tenant_id` (key), `needs_you`, `bank_lines_to_review`, `receivables_overdue_count`, `receivables_overdue_total`, `payables_overdue_count`, `payables_overdue_total`, `currency`, `close_state`, `refreshed_at` |

Totals are `NUMERIC(28,4)` and render through `render::format_money`.

`entity_memberships` and `tenant_assignments` each gain a nullable `firm_id`. A row with `firm_id` set is an assignment (requirement 3.3). The exact-table check in `tests-container/tests/schema_diff.rs` covers the tenant template only, so no list changes there.

`firm_client_summary_currencies` (revision `m20261225_000027`) holds one row per workspace and currency with overdue items; it is removed with its summary row (`ON DELETE CASCADE`).

## Rules

- **Ceiling (3.2).** `role_within(role, highest)` is true when `roles::capabilities_for(role, default_scopes(role))` is a subset of the same for `highest`. No ranking table: it follows `finance/authorization/roles.rs` if roles change.
- **Assign (3.1 to 3.4).** One catalog transaction: check the caller is PARTNER or MANAGER, the attachment is ACTIVE, the ceiling holds, and no membership without this `firm_id` exists; then write the assignment and membership the way `workspaces/members.rs` accepts an invite, with `default_scopes(role)` and `firm_id`.
- **End (1.4, 2.5).** One transaction ends memberships `WHERE firm_id = $firm` for the workspace (or for the person, on removal from the firm) and marks the attachment ENDED. Authorization reads membership on every request, so access stops at once.
- **Lowering the ceiling (3.5).** Same transaction rewrites role and scopes of rows above it and bumps `authorization_version`.
- **Links.** `lmf_` prefix; hashing, expiry, single use and the open-link cap follow `workspaces/members.rs` (`create_link`, `revoke_link`, accept).
- **Not a firm member (4.6).** Every firm route answers 404 for a firm the caller is not in.
- **Open links.** `GET …/firms/{id}/links` lists the links that can still be used (not used, not withdrawn, not expired), newest first, for a PARTNER or MANAGER: `{links: [{id, kind, firm_role, note, created_at, expires_at}]}`. A link's token is given once, when it is created; only its hash is stored, so it cannot be listed.
- **Counts follow visibility.** `clients` on `GET …/firms` is the number of clients the caller can see: every attached client for a PARTNER or MANAGER, the assigned ones for STAFF. It is the number of rows `…/clients` answers them.

## Refusal codes

Errors are `{error: {code, message}}`. The firm routes use the workspace routes' codes (`BAD_USER_INPUT` 400, `FORBIDDEN` 403, `NOT_FOUND` 404, `CONFLICT` 409, `INTERNAL_ERROR` 500, `UNAUTHENTICATED` 401) and three of their own, all 403, so a screen can say which thing went wrong when a link is opened:

| Code | When | Routes |
|---|---|---|
| `FIRM_LINK_NOT_USABLE` | The token is unknown, already used, expired or withdrawn, or its firm is closed. One code for all of them: the holder of a dead link learns only that it is dead. | `POST …/member-links/{token}/accept`, `GET …/client-links/{token}`, `POST …/client-links/{token}/accept` |
| `FIRM_LINK_WRONG_KIND` | The link would work, but it is the other kind: a CLIENT token posted to the member-link route, or a MEMBER token given to a client-link route. A dead link of the other kind is `FIRM_LINK_NOT_USABLE`. | the same three |
| `NOT_WORKSPACE_OWNER` | The caller does not own the workspace they named (an ACTIVE `COMPANY_OWNER` membership that does not come from a firm), or it does not exist. Checked before the link, so it is the answer whatever the link's state. | `POST …/client-links/{token}/accept` |

Neither accepting route changes anything when it refuses: the link stays unspent. `FORBIDDEN` remains the answer for a firm member whose firm role is too low for the route, and for an assignment above the client's highest role.

## Summary lane (4.2 to 4.4)

Built as `firms::summary` and the `firms.client_summary` `PerEntityLane` in `finance/jobs/compose.rs` (attached in `compose_host`, so every worker runs it). Catalog revision `m20261225_000027` adds `next_filing_date`, `last_activity_at`, a check on `close_state` and the table `firm_client_summary_currencies` (`tenant_id`, `currency`, the two counts and the two `NUMERIC(28,4)` totals).

One pass for one workspace:

1. One catalog read: is a firm ACTIVE-attached, and is the summary younger than five minutes (`REFRESH_EVERY_SECS`)? Not attached: any summary row is deleted and the workspace is not opened. Young: nothing is done.
2. Otherwise the workspace is read under the worker's own context, in a `REPEATABLE READ, READ ONLY` transaction opened through `db::routing` and bound to the entity (`verify_execution_binding`).
3. The row and its currency rows are replaced in one catalog transaction that first takes a share lock on the attachment. Ending the attachment at the same moment waits for it and then deletes the row, so a summary is never written back for a detached workspace.

It depends on the worker being enrolled on every cloud workspace (Stage 1 defect 5). A local workspace has no attachment, so the lane costs it one catalog read and nothing else.

| Field | What it is |
|---|---|
| `needs_you` | What waits for a person in the workspace, whoever that is: approval requests still `REQUESTED` and not expired, work items `OPEN` or `BLOCKED` that are not snoozed and are not an approval's own item, and `PENDING` suggestions. It is not one person's Needs you: a person's own list can be shorter (they may not be an approver) or longer (their own chat proposals and automatic runs, which nobody else sees). |
| `bank_lines_to_review` | Bank lines with `recon_status = 'QUEUED'`: the rows of `banking/review_queue`. |
| `receivables_overdue_count`, `payables_overdue_count` | Open items with something still open and a due date before the workspace's own today, in every currency: the rule `commercial/list_with_status` uses for "Overdue". |
| `receivables_overdue_total`, `payables_overdue_total`, `currency` | What is still open on those items in the workspace's functional currency, and that currency. Zero when nothing is overdue in it. Amounts in other currencies are never converted or added in. |
| `by_currency` | `[{currency, receivables_overdue_count, receivables_overdue_total, payables_overdue_count, payables_overdue_total}]`, one entry per currency that has an overdue item, the functional currency first and the rest by code. |
| `close_state` | See below. |
| `next_filing_date` | `null`. No filing calendar exists yet (Coming up carries no statutory date either); the column is there for it. |
| `last_activity_at` | The last command a person ran that succeeded (`command_audit_events`, `principal_kind = 'USER'`). `null` when there is none. |
| `refreshed_at` | When the worker wrote the row. |

Money is read as text, held as `Decimal`, and rendered only by `render::format_money`; timestamps by `render::format_utc_isoformat`.

### `close_state`

A fixed set, checked by the table:

| Value | Meaning |
|---|---|
| `OPEN` | No period of the primary book is closed, or the first period is still open. |
| `CLOSED_TO:<YYYY-MM-DD>` | The books are closed up to and including that day: the last day of the latest `CLOSED` or `LOCKED` period that has no open period before it. |

`SOFT_CLOSED` counts as open (it can still be posted into). A period closed out of order, after an open one, does not move the date. A screen treats a value that holds an ISO date as "closed to that date" and anything else as words.

## Cross-client inbox (4.5)

Built as `firms::inbox` behind `GET /api/v2/firm/firms/{firm}/inbox?limit=&cursor=` (the firm is named in the path like every other firm route; the first draft of this design had `/api/v2/firm/inbox`).

A firm role opens no books (3.6), so the inbox is not a firm read of client data. It is the caller's own `workflow/needs_you` in each client workspace, read through the caller's own membership there, and put together.

A workspace contributes when all of these hold at the moment it is read: the firm is ACTIVE-attached to it, the caller is an active member of the firm, the caller may see the client (every client for a PARTNER or MANAGER, the assigned ones for STAFF), and the caller holds an ACTIVE membership in the workspace, through the firm or of their own. A partner who is on no client therefore has an empty inbox.

One read:

1. `firm_role` (404 for anyone not in the firm), then one catalog statement lists the workspaces in scope.
2. Each workspace, eight at a time: the same scope statement again for that workspace alone, then `authorization::resolve_context` for the caller (which checks the membership itself), then `needs_you::page` in a `REPEATABLE READ, READ ONLY` transaction opened through `db::routing` and bound to the entity, then the scope statement once more. The list from step 1 is never trusted: a client detached, or a membership ended, before or while it is read contributes nothing. A workspace that cannot be read is left out and logged, never reported as empty.
3. The items are merged newest first, then by workspace id, then by item key, and cut to the page.

Answer: `{items, next_cursor, count}`. Each item is a `workflow/needs_you` item as that read gives it, plus `workspace: {tenant_id, name}`; the client opens it by switching to that workspace and following the item as Needs you does. `count` is everything that waits in the workspaces that were read. `limit` is 1 to 100 (default 50); anything else is 400. `next_cursor` is opaque (the position `created_at | workspace | key`); a malformed one is 400. Each workspace is asked for one item more than the page from that position, so a page costs one read per workspace however deep it is. Needs you bounds each of its sources at its newest 500 rows, and so does the inbox.

## Routes (`apps/core/src/firms/http.rs`, hand-written like `api/v2/suite/`)

| Route | Who |
|---|---|
| `POST /api/v2/firm/firms`, `GET /api/v2/firm/firms` | any signed-in person; own firms only |
| `GET /api/v2/firm/firms/{id}/clients` | member (4.1) |
| `GET`/`PATCH`/`DELETE …/firms/{id}/members`; `POST …/firms/{id}/links` with `kind: MEMBER` | members read; PARTNER changes |
| `POST …/firms/{id}/links` with `kind: CLIENT`, `GET …/firms/{id}/links`, `DELETE …/firms/{id}/links/{link}`, `POST …/firms/{id}/clients` (attach a workspace the caller owns) | PARTNER, MANAGER |
| `POST /api/v2/firm/member-links/{token}/accept` | any signed-in person holding the link |
| `GET /api/v2/firm/client-links/{token}`, `POST …/accept` | workspace owner (`entity:manage`), names the workspace |
| `PATCH`/`DELETE …/firms/{id}/clients/{tenant}` | workspace owner; PARTNER may end |
| `PUT`/`DELETE …/firms/{id}/clients/{tenant}/assignments/{user}` | PARTNER, MANAGER |
| `GET /api/v2/firm/firms/{id}/inbox` | any firm member; items only from clients they can open |

These are catalog operations, like workspace membership: they are not finance commands, do not enter the action catalog or the Copilot reach table, and are never offered to the model.

`GET /auth/tenants` (`lib.rs:313-368`) adds `role`, `status` and `firm` to each mapping and filters suspended entities with the same clause `auth.rs:528` uses.

## Workspace must be named (5.2)

`auth.rs` keeps the oldest-membership fallback for GraphQL and `/ws/chat` (golden fixtures). The v2 finance and `/api/v1/copilot/*` handlers call a variant that answers 403 `workspace_required` when no workspace is named and the caller can open more than one workspace. Callers checked first: web (`accounting-api.ts` always sends it), mobile (fixed in 5.3), the local runtime (one user, one tenant), MCP.

## Screens

- Web: `/app/firm` Clients (StandardList: search, status filters with counts, sort, pin; row shows name, role, summary figures, "as of"), `/app/firm/inbox`, `/app/firm/team` (members, links, assignments), attach page for a client link, "Firm" card in Settings → Team for the workspace owner (highest role, End). Nav entry in `app/nav.ts` shown when `tenants` reports a firm membership. Switcher search in `AppShell.tsx` and `ChooseWorkspacePage.tsx`.
- Mobile: Clients and its inbox under Menu; searchable switcher in `WorkspaceScreen.tsx`.
- Vocabulary: Clients, Team, Attach, End. Status words: Needs you, Up to date, Overdue, Closed to (date).

## Left to the builder

Query shapes for the summary reads; pin storage (per person, local, like `lib/adaptive/store.ts`); exact error codes.
