# HC11-C — SPA/api-client rewire off deleted `/api/v1` financial routes

Branch `finance-os-hard-cutover/hc11c-spa-rewire`, base `finance-os-hard-cutover/integration` @ `07db8ca`.

HC11 deleted every financial `/api/v1` route; E2E proved six SPA surfaces still called them (each failing `Failed to fetch` — 404s carry no CORS headers). This lane rewires every dead call site onto the canonical `/api/v2/finance/*` surface and mounts five new reads where no canonical equivalent existed. All changes are confined to the allowed paths (`api/v2/**`, `tests-container/**`, `packages/api-client/**`, `apps/web/src/**`, `apps/mobile/**`, evidence docs) — no `patches/` drop needed.

## Per-surface disposition

| Surface | v1 call | Disposition | Canonical path |
|---|---|---|---|
| New-account modal | `POST /api/v1/accounts` | rewired | `POST /api/v2/finance/commands/core.accounts.upsert`, payload `{account_number, account_name, account_type, is_active:true}`, content-derived `commandIdempotencyKey` + `commandWithRecovery` (same-key retry → outcome resolution, never a fresh key) |
| Overview page | `GET /api/v1/overview` | new read | `GET /api/v2/finance/reads/reporting/overview` → `accounting::service::overview` (computation survives) |
| Reports page | `GET /api/v1/reports/{trial-balance,income-statement,balance-sheet}` | new reads | `reads/reporting/{trial_balance,income_statement,balance_sheet}` → `accounting::reports::*`; `?start=&end=` (`posted_at` bounds, same v1 semantics) and `?as_of=` params preserved |
| Customers/Vendors | `GET /api/v1/contacts?kind=…`, `POST/PUT/DELETE /api/v1/contacts/{id}` | new read + rewired commands | `reads/commercial/list_contacts` (kind filter + `~`-separated percent-escaped keyset cursor, UNION of canonical `parties`+`party_roles`+`party_contact_channels` and still-unmapped legacy `contacts` rows). Create → `commercial.party.create`; update → `commercial.party.update` (optimistic `expected_version` from the list's `row_version`); delete → `commercial.party.update {status:"INACTIVE"}` (the canonical deactivate — no delete op exists, and this is the truthful equivalent) |
| Settings tax section | `/api/v1/tax/{codes,packs,registrations}` + mutations | **feature-absent** | No canonical tax domain exists (hc10-domain-coverage.md §129 — jurisdiction packs deliberately retired as "evaluate" scope). SPA + mobile render a truthful "Tax packs are not available in this build." card; the Reports-page "Tax codes" MetricCard shows `— / Not available in this build` instead of firing a dead query |
| Account detail / ledger | `GET /api/v1/accounts`, `GET /api/v1/accounts/{n}`, `GET /api/v1/ledger/{n}`(+`/page`) | rewired (already canonical via siblings) | `AccountDetailPage` already consumed `reads/core/accounts`-equivalents (`findAccountByNumber`, `listAccountLines`); the dead api-client wrappers are deleted rather than re-pointed — zero consumers existed |

## New reads (all REAL queries over live tables, `wire::read`/`wire::read_tx`, registered in `ops.rs`)

- `reporting/overview` — `accounting::service::overview`; serde shape is the `types.ts` `Overview` contract verbatim (server adapts, client untouched). Gated `report:export`.
- `reporting/trial_balance` — `accounting::reports::trial_balance` over `account_activity`; `?start`/`?end` bound `posted_at` (v1 semantics kept).
- `reporting/income_statement` — `accounting::reports::income_statement`.
- `reporting/balance_sheet` — `accounting::service::balance_sheet`; `?as_of` switches cumulative vs lifetime balances.
- `commercial/list_contacts` — `wire::read_tx` (REPEATABLE READ + `verify_execution_binding`), `party:read` gate, `?kind=CUSTOMER|VENDOR`, `?limit` (default bounded, +1 row lookahead), `?cursor=<kind>~<escaped_name>~<id>` keyset. Items carry `party_id`/`row_version` (NULL while unmapped) so `party.update` rides real optimistic concurrency; unmapped legacy rows list but stay read-only until `commercial.contacts.import` claims them.

Tenant scoping: every handler resolves entity/book through the standard `wire::read` ctx (catalog → schema routing); the surviving legacy computations run on a `TenantContext` shim whose only consumed field is `tenant_id` — resolved in-catalog, never client-supplied.

## api-client call-site diff (`packages/api-client/src/`)

- `accounting.ts` — deleted dead wrappers entirely (no stubs): `accounts`, `account`, `ledger`, `accountLedgerPage`, `ledgerPage`, `postJournalEntry`, `suggestions`, `automations`, and all seven tax functions (`taxCodes`, `taxPacks`, `taxRegistrations`, `enableTaxPack`, `disableTaxRegistration`, `upgradeTaxRegistration`, `resolveTax`). Rewired: `overview`/`trialBalance`/`incomeStatement`/`balanceSheet` → `unwrapV2Read` of the new reads; `contacts` → best-effort `commercial.contacts.import` (per-call idempotency key — a content-derived key would replay the old receipt without claiming new rows) then a 40-page-capped keyset fold of `list_contacts`; `createContact`/`updateContact`/`deactivateContact` → `party.create`/`party.update` with UPPERCASE wire enums and all required spec fields; `upsertAccount` → `core.accounts.upsert`.
- `types.ts` — deleted `LedgerRow`, `GeneralLedger`, `LedgerPage`, `LedgerPageEntry`, `AccountLedgerPage`, `Automation`, all `Tax*` types; `Contact` gained `party_id: string | null` and `row_version: number | null` (NULL ⇒ unmapped ⇒ read-only).

## SPA / mobile diffs

- `ContactsPage.tsx` (web) + `ContactsScreen.tsx` (mobile): `updateContact(editing, patch)` / `deactivateContact(contact)` signatures; the Deactivate affordance renders only when `is_active && party_id != null`.
- `SettingsPage.tsx` (web) + `SettingsScreen.tsx` (mobile): all tax queries/mutations/components removed; `TaxUnavailableCard` states the feature-absent truth.
- `ReportsPage.tsx` (web): `taxCodes` query removed; tax MetricCard is static.
- `query.test.ts`: generic fetch/abort/error tests re-pointed from `accounts()` to `tenants()` (mechanics unchanged).

## Residual `api/v1` call sites — ZERO beyond the allowed survivors

```
$ grep -rhoE "api/v1/[A-Za-z_/{}][A-Za-z_/{}.-]*" packages/api-client/src apps/web/src apps/mobile/src | sort | uniq -c
      4 api/v1/media
      3 api/v1/copilot/runs/
      3 api/v1/copilot/conversations
      2 api/v1/media/
      2 api/v1/local/cloud/connect
      2 api/v1/copilot/proposals/
      2 api/v1/copilot/conversations/
      2 api/v1/copilot/chat
      1 api/v1/media/stats
      1 api/v1/local/status
      1 api/v1/local/session
      1 api/v1/local/cloud/disconnect
      1 api/v1/copilot/suggestions/pending
      1 api/v1/copilot/sessions/
      1 api/v1/copilot/runs/{id}/events
      1 api/v1/copilot/models
      1 api/v1/copilot/capabilities
```

Only copilot/media/local — the retained non-financial surface (AGENTS.md).

## Test coverage (new, real router + real PG via testcontainers)

`tests-container/tests/api_v2_surface.rs`:

- `v2_commercial_list_contacts_unions_legacy_and_parties` — seeds the legacy `contacts` table verbatim + one `commercial.party.create`; asserts union listing with `party_id:null` pre-import, mapped rows post-`contacts.import`, `party.update` deactivate → `is_active:false`, kind filter, and `limit=1` cursor paging without overlap/drop.
- `v2_reporting_reads_answer_over_posted_journals` — flips `legal_entity_profile.migration_state='ACTIVE'` (the cutover switch), posts two real `journal.post` commands, then asserts every read's `{ok,data}` shape and values: overview totals/activity, trial-balance row content + balanced, income-statement sections, balance-sheet sections + `liabilities_plus_equity`, and `?start`/`?end` bound semantics on `posted_at`.

## Gate results

| Gate | Result |
|---|---|
| `CARGO_INCREMENTAL=0 cargo test` (apps/core default suite) | 200/200, 0 failed (11 test binaries) |
| `cargo clippy --all-targets -- -D warnings` (apps/core) | clean |
| `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | clean |
| `run-suite-counted.py --min-executed 500 --max-ignored 0` (tests-container) | **suites=72 executed=664 passed=664 failed=0 ignored=0** — FINANCE-GATE-PASS (624s) |
| `npx turbo run lint --filter=@finops/web` | green |
| `npm run build -w @finops/web` | green (vite, 1.05s) |
| `vitest run` (apps/web) | 69/69 |
| `vitest run` (packages/api-client) | green |
| `npx tsc --noEmit` (apps/mobile) | clean |
| `npx jest` (apps/mobile) | 18/18 |
| `tsc --noEmit` (packages/api-client) | clean |

## Notes / residual truths

- `contacts()` runs the import sweep best-effort on each list call: the UI page renders immediately even when the caller lacks `party:write`; mapped rows appear after a succeeding import.
- Canonical `party.update` upserts channels by `channel_key` — there is no channel delete, so clearing email/phone in the editor is a canonical-op limitation (fields that stay set stay set).
- `workspaceKeys.tax*` / `invalidateTaxWrites` remain in `lib/query.ts` (pure key vocabulary exercised by the invalidation matrix tests); nothing queries them now.
- Mobile `AccountsScreen`/`OverviewScreen`/`ReportsScreen` needed no edits — they already went through the shared `accountingApi`/`finance` helpers that now resolve to v2.
