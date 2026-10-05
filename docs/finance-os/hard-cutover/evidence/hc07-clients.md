# HC07 — Supported clients, CORS/SSE and assertion porting

Branch `finance-os-hard-cutover/hc07-clients` → base
`finance-os-hard-cutover/integration` (tip `3f3cd77`, post-HC04/05/08/09).

Moves every supported finance caller on the active clients (Vite web SPA +
Expo SDK 57 mobile) onto `/api/v2/finance/*`, closes the LM-PAR-07 CORS gap,
and ports the legacy-suite assertions that still carry invariants into the
active vitest suite. Desktop (Tauri shell) needed no edits — it wraps the
same SPA + `ledgermind-local` whose `app_router_with` already mounts the v2
router.

## What moved to v2

| v1 caller | v2 surface | Notes |
|---|---|---|
| `accountingApi.accounts()` (Accounts page, Banking picker, Settings tax-pack modal, mobile mirrors) | `GET reads/context/active_primary_book` + `GET reads/core/accounts?book_id=` | book resolved once per tenant via `usePrimaryBook()` (tenant-scoped `financeBook` key); full chart folded over keyset pages (200/page, 40-page cap) |
| `accountingApi.account(number)` (AccountDetail) | ordered scan of `reads/core/accounts` (`findAccountByNumber` — early exit once the sorted list passes the number) + optional `reads/core/account?id=` | **server contract is `?id=`, not `?account_id=`** — the hand client had it wrong; fixed consumer-side in `finance-v2.ts` (zero existing callers) |
| `accountingApi.accountLedgerPage(number)` | `GET reads/temporal/journal_lines?spec={book_id,account_id,cursor,limit}` | ascending chronological (v1 was newest-first) — page appends via `useInfiniteQuery` + `page.next_cursor`/`has_more`. **GAP:** rows carry no per-line `running_balance`; the column is dropped, `reversal_of` marker shown instead |
| `accountingApi.postJournalEntry()` | `POST commands/journal.post` via `commandWithRecovery` | content-derived persistent key `commandIdempotencyKey(scope, payload)` = `{scope}-{sha256(canonicalize(payload))}` — same logical op ⇒ same key across TanStack/transport retries AND crash replays; `{idempotency_key, payload}` body; transport failure → same-key retry → `GET outcomes/journal.post/{key}` receipt recovery |
| `accountingApi.automations()` | `GET reads/copilot/list_automations` | `audit:read`-scoped; rows render `schedule_kind · approval_mode · next_due_at` |

New shared surface: `apps/web/src/lib/finance.ts` + `apps/mobile/src/lib/finance.ts`
(one scope resolution, one paging loop, one idempotency strategy per app),
`packages/api-client/src/idempotency.ts` (Hermes-safe pure-TS SHA-256 —
no `crypto.subtle`/`TextEncoder` dependency).

## Kept on v1 — reported gaps for the controller (do NOT invent endpoints)

- `trialBalance` / `incomeStatement` / `balanceSheet` — no v2 report reads yet.
- `overview` aggregate — `money_snapshot` is a different projection (no
  activity feed / chart series / net_income); page keeps v1.
- `tax*` (packs, registrations, resolve, codes, compute/post/report) — no v2
  tax surface.
- Contacts CRUD + list — no v2 contacts reads/commands.
- `upsertAccount` — `books.initialize` is whole-book; no single-account
  create/update command exists on v2.
- Nonfinancial perimeter stays v1 by design: `media*`, `/api/v1/copilot/*`
  delegates + run-events SSE, `/auth/tenants` + `/auth/workspaces`,
  `/api/v1/local/*`, `/api/v1/preferences`.

## CORS diff rationale (`apps/core/src/lib.rs::cors_layer`)

Dispatch said `main.rs`; the builder actually lives in `lib.rs` — same
sanctioned exception applied, diff confined to `cors_layer()`. Per RM-16, and
each addition verified against a live caller:

- `last-event-id` — `sse.ts` sends `Last-Event-ID` on stream resume (server
  reads it at `api/mod.rs`); non-safelisted, so every SSE reconnect was dying
  at preflight.
- `idempotency-key` — `POST /auth/workspaces` REQUIRES it
  (`workspaces/http.rs::create_workspace`); `AuthScreens.tsx` already sends
  it → workspace provisioning was impossible from a browser.
- `PUT` — `PUT /api/v1/preferences` is mounted (`workspaces/http.rs`);
  RM-16 prescribes it for settings/policy writes.
- `x-book-id` — the v2 command-scope header: `RequestSelection.book_id`
  resolves ONLY from this header (`wire.rs`), so a browser `journal.post`
  cannot reach the wire without it. Found the hard way by live E2E — the
  first CORS revision allowed the v2 surface but not the scope header, so
  the write died at preflight. `x-entity-id` (the other scope header) is
  deliberately NOT added: no client sends it today; controller note below.
- Deny-by-default kept: no wildcards added; gate test now also asserts an
  unlisted header (`x-evil`) is refused.

`infrastructure_gate.rs::mounted_server_surface` updated in lockstep: the
pinned `access-control-request-headers` string now includes
`last-event-id,idempotency-key,x-book-id`, required methods include `PUT`,
and the v2 OPTIONS preflight against `/api/v2/finance/commands/journal.post`
requests `x-book-id` — exactly what the client sends.

## Ported assertions (legacy `{app,components,lib}` → active vitest)

New file `apps/web/src/lib/finance.test.ts` (22 tests) — every assertion that
mattered on the retired trees, retargeted at the v2 surface — PLUS the wire
contract pins live E2E proved the suite was missing:

- **Exact money** (from `lib/money/decimal.test.ts` + `decimal.property`):
  `sumMoney`/`scaledMoney`/`formatScaled` — 0.1+0.2=0.3 trap, no junk
  coercion, always-4dp grouped rendering, huge-magnitude sums.
- **Ledger paging** (from `lib/ledger/paging.property`):
  cursor-forwarding-verbatim, stop at `next_cursor:null`, bounded fold
  (40-page cap), ordered-scan early exit — now asserted against the real
  keyset URL shape (`book_id`, `cursor`, `?id=` contract).
- **Tenant/book isolation** (from `lib/auth/tenant-context*`): book-scoped
  `workspaceKeys.accounts(t, bookId)` shape, `invalidateLedgerWrites` covers
  the `books(t)` prefix, workspace switch wipes book caches (no A→B bleed).
- **Journal form → wire contract** (from `journal-entry-form*`): the
  `{idempotency_key, payload:{book_id,accounting_date,description,lines}}`
  body and exact-money string fields.
- **Idempotency** (new, encodes the cutover invariant): content-derived key
  is stable across identical calls, order-insensitive, changes with content,
  tenant-namespaced; `commandWithRecovery` resends the SAME key on 5xx/0,
  resolves `outcomes/{op}/{key}` on second failure, never retries 4xx.
- **Structured errors** (from graphql client error-map tests + v2 contract):
  `{error:{code,reason,next_action}}` → `ApiError.code`/`nextAction` +
  `detail`; legacy `{error:{message}}` still maps.
- **Wire envelopes** (pinned by live E2E, below): `/reads/*` →
  `{ok:true,data:…}` via `wrap_read`; commands → top-level
  `{ok,operation,replayed,state,receipt,effects}`; `active_primary_book` →
  `data` is a bare uuid string (not a book object); `journal.post` binds
  the book via the `x-book-id` header, asserted in the suite.

SSE reconnect + Last-Event-ID + dedupe-across-reconnect was already covered
on the active stack by `src/lib/copilot-events.test.ts` — verified, not
re-ported.

## Live E2E verification (recorded, dev-auth box)

A UI pass drove the migrated SPA in Chrome against a provisioned fixture
tenant + book (dev-auth core, seeded chart/journals) — the first run
exposed two defects the unit suite had masked:

1. **Envelope blindness** — the generated client's reads return the
   `{ok:true,data}` envelope; the app layer read `data` fields off the
   envelope itself → every screen rendered empty. Fix: `unwrapV2Read`
   (`packages/api-client`, applied in `financeV2Api.reads.*` and at the
   generated-client call sites), tolerant of bare payloads. The suite's
   mocks then silently encoded the same wrong shape; they now use the real
   wire envelopes.
2. **Claim-scope header** — `journal.post` sent only the payload
   `book_id`; the server binds claim scope via `RequestSelection`, which
   reads the `x-book-id` header → 403 `claim_scope_mismatch`. Fix:
   `CallOptions.headers` seam + `postJournalEntry` sends `x-book-id`;
   `x-book-id` added to the CORS allowlist (the header alone died at
   preflight before that) and to the gate pin. Also verified live:
   `active_primary_book` returns `data` as a bare uuid string — handled.

Retest results and the recording link live in the PR discussion. The
dev-auth `/dev/token` seed tenant is not entity-bound, so v2 calls on it
correctly surface the 403 card — provisioning fixtures per the skill note
is the recipe future lanes should reuse.

## Verification (executed on this box)

| Command | Result |
|---|---|
| `npx tsc --noEmit` (`packages/api-client`) | clean |
| `npx tsc --noEmit` (`apps/web`) | clean |
| `npx tsc --noEmit` (`apps/mobile`) | clean |
| `npx turbo run lint --filter=@finops/{api-client,web,mobile}` | 3/3 pass, `--max-warnings=0` |
| `npx vitest run` (`apps/web`) | **52 files / 300 tests pass** (incl. new `finance.test.ts` 24/24 — envelopes now mocked to the real wire shapes + bare-uuid/read-shape pins) |
| `npx vite build` (`apps/web`) | clean, 161 modules, 1.75s |
| `npx jest` (`apps/mobile`) | **3 suites / 18 tests pass** |
| `cargo clippy --all-targets -- -D warnings` (`apps/core`, `CARGO_INCREMENTAL=0`) | clean (2m08s; only pre-existing dsir future-incompat notice) — re-run after the `x-book-id` addition below |
| `cargo test --manifest-path tests-container/Cargo.toml --test infrastructure_gate` (`apps/core`, Docker up) | **4/4 pass** — `mounted_server_surface` runs the full CORS pin incl. `x-book-id` + the v2 OPTIONS preflight requesting it |

## Remaining gaps / notes for the controller

1. `reads/core/account` client param fix (`?id=` not `account_id=`) — see
   table above; server contract pinned by test.
2. `reads/context/active_primary_book` returns `data` as a **bare uuid
   string** (the handler serializes `Option<Uuid>`), not a book-row object
   — clients must not treat `data` as a record. Pinned in tests.
3. `journal.post` binds book scope via the **`x-book-id` HTTP header**
   (`RequestSelection`), not the payload's `book_id` — the payload field
   alone yields `claim_scope_mismatch` (403). Worth documenting on the v2
   surface; `x-entity-id` is the sibling header — no client sends it yet,
   so it is deliberately not CORS-allowed in this lane; multi-entity
   selection will need it added.
4. Dev-auth `/dev/token` seeds a tenant that is NOT entity-bound → every
   `/api/v2/finance/*` call on it answers `tenant_not_bound_to_entity`
   (403). E2E lanes need the provisioned-tenant fixture recipe
   (`identity.provision_company` + SQL-seeded PRIMARY/ACTIVE book + FY +
   period + chart). Worth surfacing as a dev-auth convenience or a seed
   flag — today every lane has to re-discover it.
5. `temporal/journal_lines` rows lack `running_balance` → detail page drops
   the cumulative column (shows `reversal_of` marker). If the v1 column
   must return, the read needs to surface it.
6. No single-account upsert command — NewAccount modal/sheet stays v1
   `upsertAccount` until `accounts.upsert` (or equivalent) exists.
7. Reports/overview/tax/contacts stay v1 per the gap list — these are the
   concrete reads/commands HC needs next.
