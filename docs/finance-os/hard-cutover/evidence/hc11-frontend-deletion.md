# HC11-B — frontend/dependency/docs deletion evidence

**Lane:** HC11-B (JS side of the retirement manifest)
**Branch:** `finance-os-hard-cutover/hc11b-frontend-deletion` off
`finance-os-hard-cutover/integration` (tip `0c6e028`)
**Date:** 2026-10-05

## Scope delivered

- **RM-12** — deleted the retained `apps/web/{app,components,lib}`
  Next.js/urql trees (47 test files + implementation files) and the deps that
  existed only for them.
- **Stale launch configs / examples / parallel docs** — removed dead
  `VITE_GRAPHQL_URL`/`VITE_WS_URL`/`graphqlUrl`/`websocketUrl` surface;
  SUPERSEDED banners on earlier-wave docs; updated AGENTS/CONTRIBUTING/
  contributor-guide/README references.
- **RM-20** — `docs/finance-os/{TASKS.md,progress.json}` archived under
  `docs/finance-os/archive/` with supersession headers pointing at
  `hard-cutover/tasks.json`.

## Deleted dependencies (apps/web only; removal-only, no bumps)

| Package | Was | Why safe |
|---|---|---|
| `next` | 14.2.35 | Only the deleted `app/` tree was a Next app; the live app is Vite (`src/`) |
| `urql` | 5.0.3 | Only the deleted `lib/graphql` client used it; live surface uses TanStack Query + `packages/api-client` |
| `graphql` | 16.14.2 | urql peer + `lib/graphql/operations` — both dead |
| `decimal.js` | 10.6.0 | Only `lib/money/decimal*` used it; live money codec is bigint scale-4 in `packages/api-client/src/money.ts` (residual lockfile entries are jsdom's own dep) |
| `@tanstack/react-table` | 8.20.5 | Only `lib/columns` + ledger columns used it in web; **still a live dep of `packages/ui` (data-table.tsx)** — removed from apps/web only |
| `fast-check` (dev) | 4.8.0 | Only dead `*.property.test` files used it; `packages/ui` keeps its own 3.23.1 |
| `tailwindcss`/`autoprefixer`/`postcss` (dev) | — | Only dead `tailwind.config.ts`/`postcss.config.mjs`/`app/globals.css`; live `src/styles.css` has no `@tailwind` directives (residual postcss entries are vite/expo transitive deps) |

`npm install` after manifest edits: `removed 51 packages`. Lockfile check:
no `node_modules/next`, `node_modules/urql`, `node_modules/graphql` entries
remain; remaining `decimal.js`/`postcss`/`postcss-value-parser` entries are
transitive deps of live packages (jsdom, vite, expo metro-config);
`@tanstack/react-table`, `fast-check`, `tailwind-merge` remain as
`packages/ui`'s declared deps.

## Fixture port ledger (all 47 deleted suites classified)

### PORTED — re-expressed on the canonical surface (this lane)

| Legacy fixture | Ported to | What it now pins |
|---|---|---|
| `components/money-cell{.test,.property.test}.tsx` | `displayMoney()`/`isMoneyString()` in `src/lib/finance.ts` + api-client; tests in `src/lib/finance-port.test.tsx` | Invalid Monetary_String renders the `—` marker, never a numeric approximation; valid strings render verbatim; codec acceptance rule (no exponent/space junk) |
| `components/journal-entry-form{.test,.property,.integration.test}.tsx` (totals + submit gate) | `journalTotals()` in `src/lib/finance.ts` + `JournalEntryModal` gate in `AccountsPage.tsx`; unit + component tests in `finance-port.test.tsx` | Empty fields read as 0; totals in exact decimal (the 0.1+0.2 float trap); unbalanced difference shown; `Post entry` disabled unless debits===credits exactly AND all amounts parse |
| `app/(dashboard)/accounts/page{.test,.property.test}.tsx` (completeness) | `isCompleteBookAccount` filter inside `listBookAccounts` (`src/lib/finance.ts`) + test | Rows missing any rendered field are dropped, never shown with placeholder cells |
| `lib/graphql/client.test.ts` (Property 1: headers) | `finance-port.test.tsx` scoped-headers test | Every scoped call carries `authorization: Bearer` AND `x-tenant-id` |
| `components/journal-entry-form` Post button label | `JournalEntryModal` (was already on canonical surface) | Labeled "Post entry", opens the review contract of the ported gate |

New canonical helpers: `isMoneyString` in `packages/api-client/src/money.ts`
(scale-4 codec's own acceptance rule); `displayMoney`, `journalTotals`,
`JournalDraftLine`, `JournalTotals`, `INVALID_MONEY_MARKER`,
`isCompleteBookAccount` in `apps/web/src/lib/finance.ts`. `JournalEntryModal`
exported for the component-level gate test.

### COVERED — already pinned by HC07/query port (no re-port needed)

| Legacy fixture | Existing coverage |
|---|---|
| `lib/money/decimal{.test,.property,.arithmetic.property.test}.ts` | `src/lib/finance.test.ts` — scale-4 bigint codec, junk→0, exact sums, `formatScaled` parity; `packages/api-client` money tests |
| `lib/ledger/paging.property.test.ts` | `finance.test.ts` — keyset paging, cursor continuation, `{ok,data}` envelopes |
| `lib/active-workspace.test.ts`, `lib/auth/tenant-context{.test,.property.test}.tsx` | `src/lib/query.test.ts` — tenant-scoped keys, cache wipe on workspace switch, superseded-response invariant, targeted invalidation |
| `lib/graphql/client{.test,.property,.epoch.property.test}.ts` (wire shape, idempotency, epoch) | `finance.test.ts` — journal.post wire contract, `x-book-id`, idempotency key, structured errors, book-scoped cache keys |
| `lib/graphql/{operations,auth-error-handling}.test.ts` | `query.test.ts`/`finance.test.ts` — ApiError kind mapping incl. auth-error classification (the operations themselves are a dead wire — see DROPPED) |

### DROPPED — with reason

| Legacy fixture | Why dropped |
|---|---|
| `lib/auth/session.test.tsx` | Legacy decoded a local JWT; canonical surface resolves tenant via `/auth/tenants` + `active_tenant_context` (pinned by `resolveActiveWorkspace` tests) |
| `lib/graphql/operations.test.ts` | Pins the retired GraphQL document surface itself; nothing can call it |
| `lib/realtime/{client,crypto,envelope}*.test.*` | Realtime/DM never reached the canonical surface (`MessagesPage` is an empty state); retiring with the tree |
| `components/reconciliation-override-form*.test.*` | **Feature absent on canonical surface** — reconciliation override form was never ported to `src/`; flagged for controller (UX gap, not just test debt) |
| `components/selection-bar*.test.*` + `lib/csv/export.test.ts` | **Feature absent** — multi-row selection + CSV export don't exist on the canonical ledger surface; flagged |
| `components/scope-gated-action*.test.*` | Canonical surface has no client-side scope flags — server 403s enforce; error-kind mapping pinned instead. Flagged: legacy hid gated actions, live shows them and surfaces the error |
| `components/document-viewer*.test.*` | Legacy pinned SAS-URL expiry UI; live documents use blob download — no SAS-URL mechanism exists to test |
| `components/{command-palette(-overlays),overlay-provider,dashboard-layout,bridge-panel,dm-panel,sign-in-gate}` suites | Dead components — no canonical equivalents; their live counterparts (`AppShell`, `AuthScreens`, `CopilotPage`) have their own coverage |
| `app/(dashboard)/{ledger/page,documents/page,reconciliation/page,messages/page,shell-wiring.smoke,visual-fidelity.example,toolchain-smoke}` + `app/(marketing)/*` + `app/auth/callback` suites | Next.js page/router chrome only — wire behavior they asserted is pinned by `finance.test.ts`/`query.test.ts` on the v2 surface; visual-fidelity/marketing tests were `.example.` samples |
| `lib/columns.test.tsx` | Dead `@tanstack/react-table` column defs for the deleted ledger page |
| `app/(dashboard)/accounts/account-selection.ts` + `components/{accounts-* helpers}` | Non-test support files of dead suites |

## Stale-config / docs sweep

- `src/lib/runtime-config.ts`: removed `graphqlUrl` + `websocketUrl`
  (defaulted to retired `/graphql` + `/ws/chat`; nothing consumed them).
  `foundation.test.tsx` pin updated.
- `docker-compose.yml` web service: removed dead `VITE_GRAPHQL_URL` +
  `VITE_WS_URL` env vars.
- `vitest.config.ts`: include now `src/**` only; `@` alias repointed `./`→`./src`.
- `vite.config.ts`: removed `@legacy` alias (pointed at deleted roots).
- `tsconfig.json`: `@/*` paths `./ *`→`./src/*`; dropped `next-env.d.ts`.
- `.eslintrc.cjs`: dead `.next/`/`next-env.d.ts` ignores → `dist/`.
- `.gitignore`: Next entries → `dist`/`coverage`.
- `turbo.json`: build outputs `.next/**` removed.
- `docs/finance-os/{PLAN.md,handoff.md}`: SUPERSEDED banners (describe the
  earlier wave's dual-runtime compatibility as current).
- `docs/finance-os/README.md` precedence paragraph, `CONTRIBUTING.md`
  (retained-tree bullet + Finance OS program section),
  `docs/finance-os/oss/contributor-guide.md` (same two spots),
  `AGENTS.md` `@finops/web` row + tailwind reference: updated to the single
  canonical surface.

## Flags for controller / follow-up lanes

- `apps/core/src/local/http.rs` `runtime_config` handler still emits
  `graphqlUrl`/`websocketUrl` keys the SPA no longer reads —
  `docs/finance-os/hard-cutover/patches/hc11b-runtime-config-keys.patch`
  (apps/core is outside lane scope).
- `scripts/local-plane-rehearsal.sh` calls `/api/v1/*` — left in place: it is
  pinned reproduction evidence for HC10 (`hc10-local-plane.md`). Revisit when
  the v1 perimeter itself retires.
- `docs/finance-os/oss/dependency-inventory.md` is a generated snapshot
  (2026-10-02, base `85bca65`) — now stale w.r.t. deleted deps; needs
  regeneration after this lands.
- `docs/finance-os/{execution-plan.json,controller-prompt.txt,verify_execution_plan.py}`
  reference the archived ledgers — left as earlier-wave tooling
  (`--state` takes an explicit path, so the validator still works against
  `archive/progress.json`).
- Reconciliation-override form, selection-bar/CSV export: features absent on
  the canonical surface (see DROPPED) — product gap, needs a scope decision.
- `npm run format -w @finops/web` / `-w @finops/api-client` show **pre-existing
  drift** (17 and 11 files respectively at base, unrelated files); files
  touched by this lane were formatted.

## Commands + counts

```
npm install                                   → removed 51 packages (lockfile consistent)
npx turbo run lint --filter=@finops/web       → 1 successful
npm run build -w @finops/web                  → vite build ✓ 161 modules, 370 kB
cd apps/web && npx vitest run                 → 5 files, 69 tests passed
npm run build -w @finops/api-client           → tsc --noEmit clean
npm run lint -w @finops/api-client            → clean
npm test -w @finops/api-client                → 6 tests passed
cd apps/web && npx tsc --noEmit               → clean
```

Deletions: 47 test/spec files + ~53 implementation/config files
(`git rm -r app components lib` + `next.config.mjs`, `tailwind.config.ts`,
`postcss.config.mjs`); `package-lock.json` regenerated by `npm install`.

Diff size: 122 files, +177 / −16,784 (excl. lockfile).
