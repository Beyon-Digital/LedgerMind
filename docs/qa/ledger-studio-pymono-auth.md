# LedgerMind web authentication with Py-mono

Contract reference: Py-mono
`dbd721b194152ff74b6e68ab081e6d575d7c8794`. This document describes the
browser public-client integration. **Actual-service acceptance passed 8/8** on
26 October 2026, using the real Py-mono service, production LedgerMind browser,
core and PostgreSQL. Both email and phone OTP used its isolated, non-delivering
DevNoop sink. This establishes local service integration; external email/SMS
delivery and deployed client configuration remain unverified. Controlled issuer
failure tests are separate evidence.

## Public client and matching configuration

Use authorization code + PKCE S256, `token_endpoint_auth_method: none`, grants
`authorization_code` and `refresh_token`, and response type `code`. There is no
browser client secret, OTP broker or public-client introspection credential.
Production sign-in opens Py-mono's hosted page for email/phone OTP and consent.
LedgerMind's development email form remains labelled **No email is sent** and
must not be enabled as production authentication.

These are non-routable, non-secret HTTPS examples, not approved deployment values:

| Meaning | Browser build variable | `/runtime-config.json` key/value | Core / issuer setting |
| --- | --- | --- | --- |
| LedgerMind API transport | `VITE_API_URL` | `apiBaseUrl: https://api.ledger.example.invalid` | Actual core deployment address |
| OAuth issuer | `VITE_AUTH_ISSUER_URL` | `authIssuerUrl: https://identity.example.invalid` | Core `AUTH_SERVICE_ISSUER_URL` must match the issuer in the token |
| Public client ID | `VITE_AUTH_CLIENT_ID` | `authClientId: ledgermind-web` | Same registered Py-mono `client_id` |
| API resource / audience | `VITE_AUTH_AUDIENCE` | `authAudience: https://api.ledger.example.invalid` | Core `AUTH_SERVICE_AUDIENCE` and client `allowed_resources` contain this exact URI |
| Signing keys | — | — | Core `AUTH_SERVICE_JWKS_URL=https://identity.example.invalid/.well-known/jwks.json`; absent an override, core uses `<issuer>/.well-known/jwks.json` |
| Hosted mode | — | `local: false`, `desktop: false` | Hosted core must not be presented as the local/Tauri runtime |
| Browser origin | — | `https://ledger.example.invalid` | Core `CORE_CORS_ORIGINS` and Py-mono `AUTH_SERVICE_CORS_ALLOWED_ORIGINS` include this origin |

Runtime configuration overrides the corresponding build values. Register
`https://ledger.example.invalid/auth/callback` exactly. `resource` is a resource
URI, not the client ID, issuer or a loose host match; it is sent on authorize,
code exchange and refresh. API transport and resource identity are separate
concepts even when the example uses the same URL. Keep path/trailing-slash choices
consistent. Core validates RS256 signatures, issuer, audience, expiry and access
token type against the configured issuer/JWKS; changing the JWKS URL does not
change the expected issuer.

The requested and registered scope set is exactly these **13 scopes**:

```text
openid profile email ledger:read ledger:write tax:read tax:write
media:read media:write workspace:read workspace:write invoice:approve copilot:write
```

Py-mono checks requested scope membership against the client allowlist. Do not
replace the list with `*`, or grant administrative scopes to make a test pass.
The service deliberately expands `profile` to `profile:read`; the strict local
service test therefore expects these 13 requested scopes and that one canonical
addition, with no other grants. See the pinned
[scope normalization](https://github.com/Beyon-Digital/Py-mono/blob/dbd721b194152ff74b6e68ab081e6d575d7c8794/backends/rust/auth_service/src/services/scope.rs).

The callback rejects malformed or inconsistent JWT claims before publishing a
browser session: RS256 shape, issuer, resource audience, access type, UUID subject
and future expiry. If an ID token is supplied, its issuer/client audience, ID type,
expiry and public subject must agree. These are consistency checks on the token
endpoint response; core performs the authoritative signature/JWKS validation.

## Managed registration and approval boundary

The account/application owner or permitted administrator can create a managed
public client through this exact route:

```http
POST /v1/console/accounts/{account_id}/applications/{application_id}/clients
Content-Type: application/json
```

```json
{
  "name": "LedgerMind web",
  "client_id": "ledgermind-web",
  "application_type": "web",
  "issuer": "https://identity.example.invalid",
  "redirect_uris": ["https://ledger.example.invalid/auth/callback"],
  "allowed_resources": ["https://api.ledger.example.invalid"],
  "allowed_scopes": [
    "openid", "profile", "email", "ledger:read", "ledger:write",
    "tax:read", "tax:write", "media:read", "media:write",
    "workspace:read", "workspace:write", "invoice:approve", "copilot:write"
  ],
  "otp_backend_only": false
}
```

`directory_id` is optional and must name an owned, approved directory; otherwise
the managed creation path uses the account's home directory. It atomically binds
account/application ownership and creates the public `none`/code/refresh policy
above, with broker and introspection disabled. Production `web` callbacks require
HTTPS; the HTTP loopback exception belongs to `native` registrations and does
not justify downgrading a production web client.

At this pinned revision there is **no generic managed-client console PUT/PATCH**.
Existing client policy changes use System Admin
`PUT /api/admin/oauth-clients/{client_id}`. Its update body permits only optional
`name`, `allowed_scopes`, `redirect_uris`, `allowed_resources` and
`otp_broker_enabled`. It does not accept client ID, issuer, directory or
compatibility-adapter changes. Keep `otp_broker_enabled` false for this browser
integration. Do not invent a console client-settings endpoint.

The application also needs active status, an active funded wallet, an enabled
`channel_status.email_otp: true` and its approved sender. Phone delivery separately
needs an enabled/configured supported phone channel. Application settings use
`PUT /v1/console/accounts/{account_id}/applications/{application_id}` with optional
`name`, `slug`, `status`, `branding` and `channel_status`; review the existing
channel map before replacing it.

**Approval is required before production registration or settings writes.** The
review must identify the account, application, directory, stable client ID,
issuer, exact callback/resource/origin allowlists and all scope grants. These
changes determine which identities can authorize the app, where codes/tokens can
be received and which financial operations can be requested. Channel activation
and wallet/delivery changes also affect external delivery and cost. This document
does not authorize those mutations, credential access or a deployment.

Sources: pinned [managed client creation](https://github.com/Beyon-Digital/Py-mono/blob/dbd721b194152ff74b6e68ab081e6d575d7c8794/backends/rust/auth_service/src/services/saas/applications.rs#L170),
[routes](https://github.com/Beyon-Digital/Py-mono/blob/dbd721b194152ff74b6e68ab081e6d575d7c8794/backends/rust/auth_service/src/app.rs#L499)
and [administrative update contract](https://github.com/Beyon-Digital/Py-mono/blob/dbd721b194152ff74b6e68ab081e6d575d7c8794/backends/rust/auth_service/src/routes/admin.rs#L2513).

## Rotation, rejection and logout

| Boundary | Contract and client behavior |
| --- | --- |
| Token CORS | Discovery/JWKS and `/oauth/token` are public protocol CORS paths without cookies. `/oauth/revoke` is excluded from that public list, so the LedgerMind origin must be explicitly allowed in the auth service. Prefer exact origins over wildcard patterns. Browser token/revoke requests use form encoding and `credentials: omit`. |
| Refresh rotation | `POST /oauth/token` with `grant_type=refresh_token`, `client_id`, the current refresh token and exact `resource`. Py-mono rotates single-use refresh tokens without a reuse grace period; reuse invalidates the family. LedgerMind serializes rotation with Web Locks and persists a rotation marker before sending. A lost response, interruption, timeout, rejected refresh or missing replacement fails closed; it never resends the consumed refresh token. |
| Web Locks fallback | Without cross-tab Web Locks, a same-tab queue can serialize bookkeeping but cannot safely serialize refresh across tabs. The client therefore expires the session when rotation is needed and requires sign-in again rather than claiming equivalent cross-tab safety. |
| API 401 | A GET/HEAD may recover and retry once with the same captured tenant/book/cancellation context. POST/PUT/PATCH/DELETE are not replayed by the auth layer; their original failure and command receipt/idempotency recovery remain authoritative. |
| Local sign-out | Access and workspace state are invalidated immediately, cached tenant/membership data is cleared, and tabs react to session/storage events. Epoch guards prevent delayed refresh/logout results from restoring or clearing a newer login. A failed provider revoke remains a visible pending secure-sign-out retry. |
| Scoped revocation | `POST /oauth/revoke`, form `client_id` + `token`, using the refresh token when available. Public-client revocation returns empty 200 for repeated/foreign/expired/unverified no-ops too; 200 alone is not proof that an unrelated credential was revoked. Refresh-pair revocation invalidates the OAuth authorization session, not the separate hosted browser cookie. |
| Hosted logout | After revocation, navigate to `/oauth/end_session`. An unexpired original ID token can supply `id_token_hint`, the exact registered `post_logout_redirect_uri` and a state bound to the current logout epoch. Do not send the API access token as the hint: its audience is the API resource, while the ID token audience identifies the client. |
| Expired ID token | Refresh responses omit a new ID token, so the browser retains the original. Py-mono only redirects with a live hosted session, valid unexpired ID-token hint and registered redirect. If the hint expires, the client navigates without those optional parameters: the hosted cookie is cleared and the service displays its confirmation page. No automatic return to LedgerMind is promised. |

Core verifies API JWTs offline; public introspection is not enabled for this
client. Revoking a refresh family or ending the hosted browser session does not
make every already-issued API JWT instantly fail at core: a copied access token
can remain valid until expiry. Session invalidation, refresh revocation, hosted
cookie logout and API access-token expiry are distinct outcomes.

This public SPA keeps its rotating token pair in JavaScript-accessible browser
storage so tabs can share one durable rotation record. It does not provide an
HttpOnly application session. Deployment approval should account for that token
storage model and the configured access-token lifetime.

Implementation: [auth/session lifecycle](../../apps/web/src/lib/auth-session.ts),
[API read recovery](../../apps/web/src/lib/session-fetch.ts) and
[authorization/callback adapter](../../apps/web/src/lib/auth.ts). Py-mono
[CORS](https://github.com/Beyon-Digital/Py-mono/blob/dbd721b194152ff74b6e68ab081e6d575d7c8794/backends/rust/auth_service/src/app.rs#L146)
and [end-session validation](https://github.com/Beyon-Digital/Py-mono/blob/dbd721b194152ff74b6e68ab081e6d575d7c8794/backends/rust/auth_service/src/routes/oauth_authorize.rs#L1301)
remain separate service contracts.

## Identity preservation and evidence limits

Managed clients default to compatibility adapters `legacy_scopes_array` and
`legacy_global_id`. These preserve array scopes and global-ID aliases/subject.
Strict clients with an empty adapter set instead issue stable pairwise UUID
subjects. LedgerMind accepts scope arrays or the space-delimited `scope` string
and selects `central_user_id`, then `auth_user_id`, then `sub`. Issuer/client/
directory/adapter changes can therefore change the catalog identity used for
existing memberships. Preserve the deployed binding or perform an explicitly
reviewed mapping/migration; do not silently rebind existing profiles, backfill
grants or assume a newly created client restores legacy access.

## Executed acceptance evidence

The actual-service browser run completed **8 passed, 0 failed, 0 browser errors**
from 17:19:54 to 17:22:52 UTC on 26 October 2026. Runtime code checkpoint:
`308cb693e955e349e4c4b1d0739131be39b82d1c`; later changes remove three stale
private fields from the public provisioning TypeScript interface and add test
helpers/evidence, without changing the served application logic. Source and
bundle hashes, check names and non-secret outcomes are committed in
[the evidence summary](ledger-studio-auth-evidence.json).

| Gate | Result |
| --- | --- |
| Actual Py-mono hosted email OTP | Incorrect code rejected; correct code and explicit consent complete public PKCE; RS256 access/ID signatures, issuer/resource/client/type/expiry, strict pairwise UUID and scope string verified |
| First company and accounting | Zero assignments to ACTIVE company, primary book and real account row; protected operation remains accessible after refresh. Read-only PostgreSQL correlation matches the signed subject and issuer |
| Actual session lifetime | Real 60-second access TTL, two tabs, exactly one shared automatic rotation, retained original ID token, stable identity/workspace and rotated pair after reload |
| Current-grant logout | Current/old refresh credentials rejected, top-level hosted logout returns through the registered callback, HttpOnly/Lax hosted cookie removed and both tabs/private caches cleared |
| Actual consumed-token reuse | Actual service invalidates the successor family; one browser refresh receives HTTP 400, automatic sign-in is required and reload makes no further refresh request |
| Actual hosted phone OTP | Fictional phone uses wrong/correct OTP, explicit consent, PKCE and a distinct UUID; zero assignments to separate company/book/accounting, no email account rows, two logins retain the same phone identity and both logouts clear the hosted session |
| Controlled issuer failure browser | 8/8, including lost/committed-503 refresh responses, revoked/expired grants, held-response logout race and revocation retry; separate from actual Py-mono |
| Web / API unit gates | 311 web tests, including 32 session and 47 callback-contract cases; 28 API-client tests. Types, web/API lint, web formatting and production build pass |

Seven existing API-client files retain baseline Prettier failures; the only
`finance-v2.ts` change removes three private fields absent from the public DTO.
No formatting rewrite or private-field exposure was used to satisfy the harness.

Cloud evidence is preserved at
`/workspace/.ledgermind-studio/pymono-auth-acceptance/` and
`/workspace/.ledgermind-studio/auth-session-browser-final/`. Earlier failed
attempts remain failed: the harness initially omitted Py-mono's `profile:read`
expansion, expected a private DTO field, rejected the hosted page's public font
stylesheet, and counted a response before its asynchronous observer completed.
The final run fixes these assertions and waits for the actual rejected response
and observer completion before testing reload/no replay.

Py-mono's pinned hosted CSS requests Google Fonts. The final network audit permits
only its exact source-defined `GET https://fonts.googleapis.com/css2` stylesheet
query, without Authorization or Cookie headers; 12 such requests were observed.
All auth/API traffic remains on the isolated loopback services, with zero
development-token requests or API interception. This static asset exception
does not widen protocol destinations or change network security settings.

The fixture guard accepts only the migrator's exact default platform account,
environment and directory, with no user/client/session/application dataset.
Fresh migration/seeding succeeds; a read-only recheck rejects the populated
fixture. No tenant or account isolation guard was weakened.

This web session lifecycle does not establish native/Tauri or physical-device
acceptance. Local API bearers and the separately authorized Cloud AI connection
have different lifecycles; refresh/revocation/logout parity for those paths is
separate and unverified. No live AI credential or provider call is needed for
these authentication checks.

## Reproducing the isolated service gate

Use a clean Py-mono checkout at the pinned SHA above and a separate Cargo target.
The actual `auth_service` and `migrate` binaries were built from that checkout;
the helper verifies the source SHA/clean tree and records both binary hashes.
It does not build, clone, load an environment file or inherit provider credentials.

```bash
python3 scripts/ledger-studio-pymono-setup.py \
  --source-root /workspace/Py-mono-auth-integration \
  --target-dir /workspace/.cache/pymono-auth-target \
  --metadata-file /tmp/ledgermind-auth-synthetic-public.json \
  --phone-otp
```

The metadata path must be new. The helper starts a uniquely labelled, loopback-only
PostgreSQL container backed by tmpfs, runs the real migrator, verifies its exact
platform baseline and seeds only this synthetic account/application/public client.
It rejects an existing user/client/session/application dataset. Email is restricted
to `@ledger.invalid`; phone is restricted to the fictional `+12025550123`. Development
`DevNoopSender` delivery is captured in launcher memory, never sent externally or
written to logs. The wrapping key exists only in process memory; encrypted signing
keys exist only in the throwaway database. Stopping the setup process stops its
service process group and removes only its own scratch container.

The LedgerMind core still needs its separately provisioned synthetic catalog,
tenant database and Redis. Start its canonical verifier against the new issuer:

```bash
bash scripts/ledger-studio-runtime.sh core-canonical \
  http://127.0.0.1:18083 http://127.0.0.1:8000/
```

Serve the production SPA with the exact public `issuer`, `client_id` and `resource`
from the metadata, using the corresponding `--auth-issuer-url`, `--auth-client-id`
and `--auth-audience` options of `scripts/ledger-studio-web.py`. Then run:

```bash
LEDGER_PYMONO_OUT=/tmp/ledgermind-auth-browser-evidence \
  node scripts/ledger-studio-pymono-e2e.cjs \
  /tmp/ledgermind-auth-synthetic-public.json
```

The harness refuses to overwrite existing evidence and retains no OTPs, bearer
tokens, authorization codes, PKCE verifiers, cookies or private keys. The localhost
test client is `native` solely for Py-mono's HTTP loopback exception; production
web registration still requires the approved HTTPS settings described above.
