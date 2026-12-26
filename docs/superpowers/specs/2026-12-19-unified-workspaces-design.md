# Unified workspaces: Local or Cloud storage, one app

Status: approved by the owner on 19 December 2026 (design and build order). Builds on ADR-0010 (hard cutover), ADR-0011 (gated AI writes), ADR-0012/0017 (design). Nothing here adds an AI write path or changes a financial invariant.

## Intent and why

LedgerMind has one codebase that runs two ways today: a hosted multi-tenant `core` and a fully local desktop runtime (`ledgermind-local`, embedded Postgres). People who want privacy and low friction want their books on their own computer. Enterprises want shared books, team roles and server-side backup. The owner does not want two products.

So there is **one app**. Each workspace is created as **Local** (its data lives on this computer) or **Cloud** (its data lives on ledgerminds.site and can be shared with a team). Only where the data is stored differs. The screens, the Copilot and the features are identical. AI inference always runs on LedgerMind's servers, for both kinds. People sign in with one account at auth.beyondigital.in. Payments (AI credits and plans) use the company's internal payments service, through code that lives in a private repository, not in this public one.

## Goals

1. A person can create a Local workspace and a Cloud workspace in the same app, see both in one workspace list, and switch between them.
2. A Local workspace's ledger, documents and media never leave the computer. Only Copilot text and the metering of it go to our servers, and the app says so plainly where Local is chosen and in Copilot settings.
3. A Cloud workspace works for teams: invitations, roles and scopes use the existing membership model. Several people use it from desktop or the web at ledgerminds.site.
4. One sign-in (OAuth with PKCE) at auth.beyondigital.in for both kinds. The hosted core verifies its RS256 tokens through the existing `AUTH_SERVICE_*` path.
5. AI credits are bought and topped up through the company's internal payments service. All payments code, keys and service addresses live in a private repository; the public repo holds only a generic credit-grant interface. The credits ledger stays the metering truth.
6. The existing UI refresh ships with it: Needs you first on Home, a more prominent Copilot entry, plain-language approve and undo text, within ADR-0017.
7. The desktop installer ships through the existing `desktop-release.yml` as `desktop-v0.1.0`.

## Non-goals

- Converting a workspace between Local and Cloud (the storage is fixed at creation). The existing `migration.*` operations could support it later.
- Syncing a Local workspace to a second computer.
- Offline use of AI. Local books work offline; Copilot needs the network.
- A second frontend, a second cache stack, Relay or gRPC (AGENTS.md forbids these).
- New AI write paths, wider autonomy presets, or changes to floor rules.

## Anti-goals (a failure even if it technically works)

- Any Local workspace data (journal, contacts, documents, attachments) stored on or sent to our servers beyond the Copilot request text the person triggered.
- The payments API key, or any server secret, present on a desktop or in the browser bundle.
- Two apps, or screens that differ by storage mode.
- Float money, estimated figures, or animated money (ADR-0017 limits stay).
- Forms, tables and settings made busier in the name of "AI first".

## Constraints

- Hard-cutover rules in AGENTS.md: exact money, immutable audit, tenant isolation, idempotency, gated AI writes. No production data reset.
- Release workflow: a tag `desktop-vX.Y.Z` whose commit is an ancestor of `origin/main`, then a finance-acceptance gate (up to about 3 hours), then every platform builds and publishes from a draft. So everything must merge to `main` first.
- **This repository is public.** No payments code, SDK copy, payments API key, webhook secret, internal service address, credential, customer data or environment file may be committed or pushed here. Every PR is checked for this before it is opened (see Public-repo hygiene).
- The payments integration is private and runs on a backend only.
- Creating Azure resources, registering the auth client, pushing the tag and merging the PR are outward-facing: each needs the owner's explicit yes at the time.
- Design rules: repository design system and ADR-0012/0013/0017 take precedence over generic design advice. Home deliberately has no in-page primary action; the shell's labelled Copilot control is the way in (ADR-0017).

## Approaches considered

**Routing local vs cloud calls**

- **A. The app routes per workspace (chosen).** Each workspace carries a `storage` value. The client picks the API base URL and the credential per workspace: Local uses the on-device runtime and its local session, Cloud uses ledgerminds.site and the OAuth token. The app already attaches `x-tenant-id` per request and caches by tenant. Cost: the hosted API must allow the desktop origin in `CORE_CORS_ORIGINS`; the app holds two credentials; the single global `apiBaseUrl` and the global `local` flag in `runtime-config.ts` have to become per-workspace.
- **B. The local runtime proxies cloud workspaces.** The SPA keeps one base URL and the local binary forwards cloud calls. Rejected: a double hop, streaming (`/ws/chat`, SSE) to proxy correctly, more security surface in the binary, and the browser at ledgerminds.site would still need route A anyway.
- **C. Two apps or two builds.** Rejected by the owner.

**Where the AI relay lives**

- **A. A new authenticated endpoint on the hosted core (chosen).** It verifies the OAuth token, checks the balance, forwards to the model provider and settles the ledger. It reuses the existing `hosted` LM provider shape (OpenAI-compatible base URL plus bearer token) that the local runtime already speaks via `cloud-session.json`.
- **B. A separate relay service.** More to run and secure, and it would need its own credits integration.

**Payments**

- **A. A private billing service holds all payments code (chosen).** It lives in the private infrastructure repository next to the internal payments service and uses its SDK there. It creates checkouts, verifies the payments webhook, and grants credits to the hosted core through a generic, authenticated credit-grant call. The public repo contains no payments code at all.
- **B. Vendor the SDK into this public repo.** Rejected by the owner: no payments code in the public repo.
- **C. Private fork of the hosted core.** Rejected: it splits the codebase for one feature.

## Decisions from the owner's review (19 December 2026)

1. **Several Local workspaces per person.** The local runtime must create, list and open many workspaces, each with its own schema in the embedded Postgres, and the create step asks for country and currency (and fiscal year) instead of the current fixed India defaults (INR, April start in `local/books.rs`).
2. **Clean start on ledgerminds.site.** There are no existing hosted users, workspaces or balances to preserve. Accounts are created from the first OAuth sign-in (the subject links to a new catalog user). New accounts get the default 100-credit free grant (`AI_CREDITS_SIGNUP_GRANT`).
3. **Plans:** a free tier with starter credits (Local workspaces, Copilot within credits); Cloud workspaces and team members need a paid team plan priced per account; a fixed number of credits per credit-pack product. Exact product keys and prices are set in the private payments service, and the public repo knows only entitlement names (for example `cloud_workspace`, `team`) and the credit-grant interface.

## Design

### 1. Workspace model

- A workspace record gains an immutable `storage`: `local` or `cloud`.
- **Cloud** workspaces are the existing hosted tenants (a `fin_t_*` schema in the tenant pool, or a dedicated database per customer through existing routing). Membership, roles, invitations and scopes are the existing workspace member model (`workspaces/`), unchanged.
- **Local** workspaces live in the local runtime's embedded Postgres under `LEDGERMIND_DATA_DIR`. The hosted side knows nothing about them: no tenant row, no data. It knows only the account and the credits ledger (balances are per account).
- Local workspaces are created on the device (country, currency and fiscal year chosen at creation) and listed by the local runtime; there is no limit but disk space.
- The workspace list in the app merges the two: cloud workspaces from the hosted API, local workspaces from the local runtime. The create-workspace step asks "Where should this workspace's data live?" with plain-words consequences (This computer, or Our servers with team access), and cannot be changed afterwards. Creating a Cloud workspace requires the `cloud_workspace` entitlement (paid team plan), checked by the hosted core from entitlements the private billing service records. Where only one is possible (the web at ledgerminds.site has no local runtime; a desktop that is offline or signed out of the cloud), the other is shown disabled with the reason.

### 2. Client routing and credentials

- Replace the single `apiBaseUrl` and `local`/`desktop` flags with a per-workspace resolution: `routeFor(workspace)` returns the base URL and how to authenticate. Tenant-scoped query keys already include the tenant, so caches stay separate; the existing workspace-switch cache wipe covers both kinds.
- Two credentials exist side by side on desktop: the local session (loopback) and the OAuth tokens (kept with the existing `session-vault`). A Local workspace needs the OAuth sign-in only for Copilot and billing; its books open without it.
- Chat, SSE and `/ws/chat` for Cloud workspaces go to the hosted origin, so the hosted API must set CORS for the desktop origin (loopback `http://127.0.0.1:8480` and the packaged webview origin) and for `https://ledgerminds.site`.

### 3. Sign-in

- auth.beyondigital.in is the OAuth provider. A LedgerMind public client (PKCE) with its redirect URIs (web and loopback desktop) and an API audience is registered there. Registration is performed in the private infrastructure repository's auth admin and needs the owner's approval when it is done.
- The app already implements PKCE and callback validation (`auth.ts`, `oauth-token-contract.ts`); this adds configuration (`authIssuerUrl`, `authClientId`, `authAudience`) for desktop, which today runs without an issuer.
- Hosted core sets `AUTH_SERVICE_ISSUER_URL`, `AUTH_SERVICE_AUDIENCE` and `AUTH_SERVICE_JWKS_URL`. `JWT_SIGNING_SECRET` stays only for the local runtime.
- The desktop's local session endpoint continues to guard on-device data; it is not exposed beyond loopback.

### 4. AI inference and credits

- Every Copilot run for either storage kind calls the hosted core's relay with the account's OAuth token. The Local runtime binds the `hosted` provider from the signed-in session (replacing the manual `cloud/connect` token paste) and refreshes it with the existing token renewal.
- The relay verifies the token, refuses a call when the balance is below the minimum reserve, forwards to the model provider (Azure OpenAI, existing), and settles credits afterwards under the existing rules (`ai-credits.md`: exact decimals, append-only ledger, once-only settle by run id, nothing held in flight). Abuse controls (my call): a model allowlist, a fixed per-call max-token ceiling, a per-account rate limit and a per-account concurrency limit, which together bound overspend from parallel calls. The call shape stays the plain OpenAI-compatible completion the `hosted` provider already speaks.
- **Recording (owner, 2026-12-25; replaces "the relay stores metering only"):** the relay stores every request and answer, encrypted, under the account that made the call, for the platform's retention period, calls from Local workspaces included. See `docs/finance-os/operations/ai-records.md`. Operational logs hold no content.
- Cloud workspaces run their agent and tools on the hosted side as today. Local workspaces run tools on the device; only the model call crosses the network.

### 5. Payments (private repository)

- **Where the code lives:** a LedgerMind billing service in the private infrastructure repository, built on its payments SDK. It holds the payments API key and webhook secret as deploy-time secrets in the private deployment. None of this is in the public repo or its CI.
- **What it does:** creates a checkout for a product key (credit pack or plan) for the signed-in account; receives and verifies the payments webhook; reads entitlements from the payments service; and tells the hosted core to grant credits, idempotently on the payments event id. Access is decided by entitlements, never by a checkout redirect.
- **What the public repo contains:** only a generic, service-agnostic **credit-grant interface** on the hosted core: an authenticated call, allowed only to a registered service principal with a dedicated scope, that adds credits to an account's balance under an idempotency key. It follows the existing credits ledger rules (`NUMERIC(20,6)`, append-only, once-only by key). It names no payment provider. It cannot be called by users or by AI (it is excluded like other person-only or service-only commands).
- **How the apps reach billing:** the app asks the hosted core for a "buy credits" link. The hosted core's deploy configuration (not committed) holds the address of the private billing service and returns its checkout URL. The desktop and web apps never hold a payments key and never call the payments service directly.
- Credits stay `NUMERIC(20,6)` in the credits ledger and are never money. Amounts shown in checkout come from the payments service, not from ledger values.

### Public-repo hygiene

- Before any push to this repo: scan the diff for secrets and internal addresses (keys, tokens, `.env` contents, private hostnames, customer or tenant identifiers, the owner's email); confirm `.env`, `.local-data/` and `out/` stay ignored and untracked; confirm no file under a payments path exists.
- The auth issuer address is a browser-facing public address and is set in deploy configuration, not hard-coded.
- Deployment parameters (hosts, resource names, subscription and tenant ids, secrets) live in the private the private infrastructure repository infrastructure folder or the cloud secret store, never in this repo. Public docs describe variables by name only.
- The Azure provisioning scripts and runbook for ledgerminds.site are written in the private repository for the same reason.

### 6. Hosted deployment on ledgerminds.site

- Resources (Azure, to be confirmed with the owner before creation; their scripts live in the private repo): PostgreSQL (catalog and tenant pool), container apps for `core` and `core-worker` (the repo's Dockerfile already builds both binaries and `docker-compose.yml` has a worker service), Redis if live fan-out is needed, blob storage for the media vault, the web SPA hosting, a secret store, DNS for `ledgerminds.site` and the API host, TLS, and a health probe on `/health`.
- Runtime posture: `CORE_DEV_AUTH` unset, `COPILOT_LM_PROVIDER=azure_openai`, `AUTH_SERVICE_*` set, `CORE_CORS_ORIGINS` set to the web and desktop origins, `FINANCE_SECRETS_KEY` set, backups per `backup-restore.md`.
- Deploys use image-only updates after the first provisioning, so settings and secrets are never re-applied by accident (settings and secrets are never re-applied by accident).
- Host names (my call): web at `ledgerminds.site`, API at `api.ledgerminds.site`.

### 7. Product surface (within ADR-0017)

- Copilot entry: a clearer label and a visible shortcut on the shell control; the empty thread leads with the person's most common tasks (existing prompt ranking).
- Home: a compact "Needs you" card above the figure tiles, one row per item with a plain reason, read from the existing Needs you read. No new primary action on Home.
- Approve and undo cards state what changes, which rule held it and how to undo it, from the existing readable-change data.
- Storage is visible but quiet: a small "On this computer" or "On our servers" label in the workspace card and workspace switcher.
- Forms, tables, the journal and settings stay plain.

### 8. Release

- All work reaches `main` through reviewed PRs. The tag `desktop-v0.1.0` (first desktop tag; `tauri.conf.json` is 0.1.0) is pushed only after the owner says so. The release runs the finance acceptance gate and builds macOS, Windows and Linux installers. Local-bundled installers keep the embedded PostgreSQL and OCR models.

## Build order (as approved)

1. **Hosted side on ledgerminds.site**: relay endpoint, `AUTH_SERVICE_*` wiring and CORS, the generic credit-grant interface (public repo); the private billing service and the Azure provisioning plan (private repo); then, with approval, provisioning, a first deploy and the auth client registration.
2. **Unified app**: per-workspace storage and routing, create-workspace choice, desktop sign-in, Copilot bound to the signed-in session, billing screens, Home and Copilot UI changes.
3. **Desktop release**: merge to `main`, tag `desktop-v0.1.0`, watch the release, verify the draft's installers and checksums, publish.

## Calls made without the owner (change any of them)

- Host names `ledgerminds.site` and `api.ledgerminds.site`.
- The relay keeps an encrypted record of every request and answer (owner, 2026-12-25; it first kept none).
- The payments integration is a separate private billing service in the private infrastructure repository (replaces the earlier vendored-SDK call).
- Names of the credit-grant interface and the buy-credits link.
- First desktop version is `0.1.0`.
- Signing out of the cloud does not lock Local books; it only disables Copilot and billing.

- Cloud workspaces opened on desktop use the hosted tool set only. On-device machine tools (ADR-0016) are a desktop capability and appear only in Local workspaces; this is a deliberate exception to "same in both".
- No sign-in gate on first launch: Local books open without an account. Sign-in is asked for when the person uses Copilot, billing or a Cloud workspace.
- `desktop-v0.1.0` is tagged only after the hosted side is live and verified (the approved order). The auth issuer, client id, audience and API origin are public, non-secret values supplied to the build as CI variables. The app still shows a clear "Cloud unavailable" state when the hosted side cannot be reached.
- The packaged webview's CORS origin is set by whatever the Tauri build actually uses; the builder reads it from the app.

## Left to the builder

- Exact API shapes for the relay, checkout and webhook.
- Token storage details on each desktop OS, within the existing `session-vault`.
- The CORS origin list for the packaged webview.
- How the workspace list handles a cloud outage (cached read-only vs hidden).
- Test layout, within the repo's counted-suite and spec conventions.

## Risks

- Fixing storage at creation means a wrong choice needs an export and re-import until a conversion feature exists.
- Local books have no server backup; the app must tell people where the data is and how to back it up.
- The release gate takes hours and can fail on unrelated suites; budget for it.
- The payments service contract (product keys, entitlements) is owned in the private infrastructure repository; product keys for credit packs must exist there before checkout works.
- Split repos mean a change to the credit-grant interface must be versioned and kept compatible between the public core and the private billing service.
