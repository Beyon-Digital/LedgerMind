# Super-user admin API contract (v1)

Single source of truth shared by `apps/core` (`src/admin/`) and `apps/admin` (SPA). Change it here first.

## Conventions

- Base path: `/api/v2/admin`. Every route requires a bearer token whose verified scopes include **`platform:admin`**. No tenant header; the caller is a platform operator, not a tenant member.
- 401 `UNAUTHENTICATED` for a missing/invalid token. 403 `FORBIDDEN` when the token lacks `platform:admin` **or** its subject is not an active row of `global_catalog.platform_admins` (the response never says which; see "Granting platform admin"). Error body everywhere: `{"error":{"code":"...","message":"..."}}`. Other codes: `NOT_FOUND` (404), `INVALID` (422), `CONFLICT` (409), `DEPENDENCY_UNAVAILABLE` (503, a workspace database did not answer within 5 seconds; retry).
- Money is an exact decimal **string with exactly 4 fractional digits** (`"499.0000"`), never a JSON number. Timestamps are ISO-8601 UTC with `+00:00`.
- Lists are cursor-paged: `?limit=` (default 50, max 200) and `?cursor=` (opaque string); response `{ "items": [...], "next_cursor": string | null }`.
- Every mutation writes one row to `global_catalog.admin_audit_log` (actor, action, target, redacted payload) in the same transaction. Secrets are never logged or returned.
- Mutations are plain JSON bodies; unknown fields are rejected (422).

## Endpoints

### Identity
- `GET /me` → `{ "subject": string, "scopes": string[] }`

### Session and revocation
- `POST /session/revoke` (no body) -> `204`. Revokes the **presenting** access token: core records its `jti` and its `session_id` in `global_catalog.revoked_access_tokens`. From that moment the token, and every other token carrying the same `session_id`, is rejected with `401 UNAUTHENTICATED` (`"token revoked"`) on **every** route that accepts an external bearer: all of `/api/v2/admin/*` including `/me`, the legacy tenant context (GraphQL, `/api/v1/*`), the finance v2 REST routes, media and the workspaces routes. The check is one indexed lookup per request and fails closed (a lookup error rejects the request). The caller must be an active platform admin (same gate as the other admin routes); an already-revoked token gets 401, which clients treat as "already signed out". Writes an audit row `session.revoke` (actor, jti and session_id fingerprints only, never the token). Denylist rows expire on their own: the `jti` row at the token's `exp`, the `session_id` row 20 minutes after revocation (access tokens live 15 minutes, and the auth service stops minting new ones once the session is revoked).
- Tokens must carry `jti` (and should carry `session_id`). A token with no `jti` cannot be revoked individually: `POST /session/revoke` answers `422 INVALID` for it, and clients should still sign out locally.

### Client sign-out sequence (apps/admin)
1. `POST /api/v2/admin/session/revoke` (3 s timeout; any outcome except network-blocked continues, 401 means already revoked).
2. `POST {issuer}/oauth/revoke` form `token=<access token>&token_type_hint=access_token&client_id=<client>` (and again for the refresh token if one is held). RFC 7009: always 200.
3. Clear every locally stored token (access, id token, refresh) and in-flight PKCE values.
4. Navigate to `{issuer}/oauth/end_session?id_token_hint=<id token>&post_logout_redirect_uri=<origin>/auth/callback&state=signed-out` so the auth service ends its own browser session; the callback page recognises `state=signed-out` and lands on the sign-in screen with a "You have been signed out" notice. If there is no id token, skip the redirect and land on the sign-in screen directly.

### Metrics
- `GET /metrics/overview?days=30` (days 1..365)
  → `{ "range_days": number,
       "tenants": { "total", "active", "suspended", "new_in_range" },
       "users": { "total", "active", "new_in_range" },
       "subscriptions": { "trialing", "active", "past_due", "canceled" },
       "mrr": [ { "currency": "INR", "amount": "0.0000" } ],
       "ai": { "runs": number, "tokens": number, "by_model": [ { "model_id", "runs", "tokens" } ],
               "by_provider_model": UsageRow[],
               "eval": EvalUsage,
               "by_tenant": [ { "tenant_id", "name", "runs", "tokens", "eval_runs", "eval_tokens" } ],
               "by_tenant_scope": "sampled",
               "sampled_tenants": number, "skipped_tenants": number, "capped": boolean },
       "series": { "tenant_signups": [ { "date": "YYYY-MM-DD", "count": number } ],
                    "user_signups":   [ { "date": "YYYY-MM-DD", "count": number } ] } }`
  MRR = sum of ACTIVE+PAST_DUE subscription prices normalised to a month (yearly / 12), per currency. `ai` is best-effort across tenants (zeros when unavailable): it samples the newest 200 ACTIVE workspaces (`capped` is true when more exist) and skips any whose database errors or times out (`skipped_tenants`). `runs`, `tokens`, `by_model` and `by_provider_model` count chat and trigger runs (`ai_runs`) only; eval spend (`agent_eval_runs`) is the separate `eval` series. `by_model` keeps its original shape, merged across providers. `by_tenant` is the top 10 sampled workspaces by chat plus eval tokens, then chat plus eval runs, then tenant id; a workspace with no run of either kind is not listed, and `by_tenant_scope: "sampled"` says the ranking covers only the sampled workspaces. Fields added after the first release (`by_provider_model`, `eval`, `by_tenant`, `by_tenant_scope`) may be absent on older servers; clients must tolerate that.
  `UsageRow = { "provider_id", "model_id", "runs", "tokens", "prompt_tokens", "completion_tokens" }`: `provider_id`/`model_id` are what actually served the runs (the recorded effective provider and model), falling back to the run's selector for runs recorded before 2e-2 and to `"unknown"` when neither exists. `"none"` means no provider was configured when the run executed; `"override"` means an engine-level test model served it. `tokens` is the budgeted total; prompt and completion are its split.
  `EvalUsage = { "runs", "tokens", "by_provider_model": [ { "provider_id", "model_id", "runs", "tokens" } ] }`, grouped on the provider and model the workspace recorded for each eval run.

### Tenants
- `GET /tenants?search=&status=&limit=&cursor=` → items
  `{ "id", "name", "tier", "region", "status": "ACTIVE"|"PROVISIONING"|"FAILED"|"SUSPENDED", "created_at", "member_count", "subscription": { "plan_code", "plan_name", "status" } | null }`
  (`SUSPENDED` is derived from `legal_entity_directory.status`; `tenants.status` is never changed.)
- `GET /tenants/{id}` → the item above plus `"entity_status"`, `"members": [ { "user_id", "email", "role", "granted_scopes": string[] } ]`, `"subscription": SubscriptionDetail | null`
- `GET /tenants/{id}/ai-usage?days=30` (days 1..365) → `{ "tenant_id", "range_days", "runs", "tokens", "prompt_tokens", "completion_tokens", "by_provider_model": UsageRow[], "eval": EvalUsage, "available": boolean, "unavailable_reason": "workspace_provisioning" | "workspace_failed" | "workspace_unavailable" | null }` over runs started (eval runs created) since UTC midnight of the window's first day. One read-only transaction in the workspace schema. 422 `INVALID` for a malformed id or `days`; 404 for an unknown workspace; a PROVISIONING or FAILED workspace answers 200 with zeros and `available: false`; 503 `DEPENDENCY_UNAVAILABLE` when its database does not answer within 5 seconds. A suspended workspace still reports its usage. Not part of `GET /tenants/{id}` (whose body is also the suspend and reactivate response).
- `POST /tenants/{id}/suspend` `{ "reason": string }` → tenant detail. Sets the tenant's legal entity to `SUSPENDED`.
- `POST /tenants/{id}/reactivate` `{ "reason": string }` → tenant detail. Sets it back to `ACTIVE`.

### Users
- `GET /users?search=&is_active=&limit=&cursor=` → items `{ "id", "email", "first_name", "last_name", "is_active", "created_at", "tenant_count" }`
- `GET /users/{id}` → item plus `"memberships": [ { "tenant_id", "tenant_name", "role", "granted_scopes": string[] } ]`
- `POST /users/{id}/deactivate` / `POST /users/{id}/activate` `{ "reason": string }` → user item. Platform operators cannot deactivate themselves (409).

### Plans and prices
- `GET /plans?include_archived=false` → `{ "items": Plan[] }` where
  `Plan = { "id", "code", "name", "description", "status": "ACTIVE"|"ARCHIVED", "created_at", "updated_at", "prices": Price[] }`
  `Price = { "id", "plan_id", "currency": "INR", "interval": "MONTH"|"YEAR", "amount": "499.0000", "status": "ACTIVE"|"ARCHIVED", "created_at" }`
- `POST /plans` `{ "code" (^[a-z0-9][a-z0-9_-]{1,62}$), "name", "description" }` → Plan
- `PATCH /plans/{id}` `{ "name"?, "description"? }` → Plan (`code` is immutable)
- `POST /plans/{id}/archive` → Plan. Fails 409 while an ACTIVE/TRIALING/PAST_DUE subscription uses it.
- `POST /plans/{id}/prices` `{ "currency": "INR" (ISO-4217, 3 upper-case letters), "interval", "amount": "499.00" (decimal string, > 0, max 4 dp) }` → Price. Prices are immutable; to change a price, create a new one and archive the old. At most one ACTIVE price per (plan, currency, interval), else 409.
- `POST /prices/{id}/archive` → Price.

### Subscriptions
- `GET /subscriptions?status=&tenant_id=&limit=&cursor=` → items `SubscriptionDetail`
  `SubscriptionDetail = { "id", "tenant_id", "tenant_name", "plan_id", "plan_code", "plan_name", "price_id", "currency", "interval", "amount", "status": "TRIALING"|"ACTIVE"|"PAST_DUE"|"CANCELED", "trial_ends_at": string|null, "current_period_start", "current_period_end", "cancel_at_period_end": boolean, "canceled_at": string|null, "created_at", "updated_at" }`
- `PUT /tenants/{id}/subscription` `{ "plan_id", "price_id", "status": "TRIALING"|"ACTIVE"|"PAST_DUE", "trial_ends_at"?: string }` → SubscriptionDetail. Creates or replaces the tenant's single live subscription; the price must belong to the plan and be ACTIVE. No payment is charged; this records the commercial state only.
- `POST /tenants/{id}/subscription/cancel` `{ "at_period_end": boolean }` → SubscriptionDetail

### AI providers
- `GET /ai/providers` → `{ "items": Provider[] }` where
  `Provider = { "id", "code", "kind": "azure_openai"|"openai"|"mock", "label", "endpoint": string|null, "deployment": string|null, "api_version": string|null, "model_ids": string[], "enabled": boolean, "is_default": boolean, "has_secret": boolean, "secret_hint": string|null (last 4 chars), "created_at", "updated_at" }`
- `POST /ai/providers` `{ "code", "kind", "label", "endpoint"?, "deployment"?, "api_version"?, "model_ids": string[], "api_key"?: string }` → Provider. `api_key` is **write-only**: stored AES-256-GCM encrypted, never returned.
- `PATCH /ai/providers/{id}` same fields, all optional; `api_key` replaces the stored secret, `"api_key": null` is not accepted (use DELETE to remove a provider) → Provider
- `POST /ai/providers/{id}/set-default` → Provider. Exactly one default; the provider must be enabled. Applies to the running process immediately.
- `POST /ai/providers/{id}/test` → `{ "ok": boolean, "latency_ms": number, "detail": string }` (a minimal completion; `detail` never contains the key)
- `DELETE /ai/providers/{id}` → 204. 409 if it is the default.

### AI providers v2: wire API, presets, model discovery
- `Provider` gains `"wire_api": "chat_completions" | "responses" | "anthropic_messages"` (default `chat_completions` for existing rows; meaningful for kinds `openai` and `azure_openai`, always `chat_completions` for `mock`) and `"preset": string | null` (the preset id used when it was created; informational). `POST` and `PATCH /ai/providers` accept both fields. `wire_api = "responses"` makes the backend call the provider with the OpenAI **Responses API** (`POST {endpoint}/responses`) instead of Chat Completions; `kind` may also gain `"anthropic"` if the backend agent finds a native Messages-API path (see its report), otherwise Anthropic is an `openai`-kind preset on Anthropic's OpenAI-compatible endpoint.
- `GET /ai/presets` -> `{ "items": Preset[] }` (static, same for every caller; the single source of truth for defaults) with
  `Preset = { "id", "label", "description", "kind", "endpoint": string|null (null = the admin must enter one), "endpoint_hint": string|null, "wire_api", "wire_api_choices": ("chat_completions"|"responses"|"anthropic_messages")[], "api_key": "required" | "optional" | "none", "supports_discovery": boolean, "docs_url": string, "suggested_code": string }`.
  Initial presets: `openai`, `anthropic`, `openrouter`, `azure-openai` (endpoint null, hint `https://<resource>.openai.azure.com/openai/v1`, kind `azure_openai`), `google-gemini`, `groq`, `mistral`, `deepseek`, `xai`, `together`, `ollama` (`http://host.docker.internal:11434/v1`, api_key `none`), `lm-studio` (`http://host.docker.internal:1234/v1`, api_key `none`), `custom-openai-compatible` (endpoint null), `mock`. Endpoints, wire API support and discovery support must be verified against each vendor's current official docs by the backend agent.
- `POST /ai/models/discover` body `{ "kind", "endpoint"?, "api_version"?, "api_key"?, "provider_id"? }` (exactly one of `api_key` / `provider_id` unless the preset needs no key; `provider_id` reuses the stored encrypted key of an existing provider, so editing never needs the key re-typed) -> `{ "models": [ { "id", "label", "owned_by": string|null, "created": string|null } ], "host": "api.openai.com", "truncated": boolean }`, sorted by id, at most 1000. 422 for invalid input, 502 `UPSTREAM` with a sanitised reason when the provider rejects the request (401/403/404/5xx; never echoing the key or raw upstream body), 504 `UPSTREAM_TIMEOUT`. This is an outbound request to an admin-supplied URL, so it is SSRF-hardened server-side (https required except loopback/host.docker.internal, link-local/metadata ranges always refused, no redirects to another host, 10 s timeout, 2 MiB response cap). It is not a mutation but IS audited (`ai_provider.discover_models`, payload: host and kind only).
- Client flow for the Add provider dialog: choose a preset -> form prefilled from it -> "Fetch models" -> searchable checklist (select all/none, selected count, manual add fallback) -> the chosen ids are sent as `model_ids`.

#### Backend notes for AI providers v2 (apps/core, verified 2026-11-15)

- Anthropic is **not** a separate `kind`: the `anthropic` preset is kind `openai` on `https://api.anthropic.com/v1` (Anthropic's OpenAI-compatible layer, Chat Completions only). `wire_api = "responses"` is refused with 422 for a provider whose endpoint host is `anthropic.com` or whose preset is `anthropic`, for `mock`, and for a preset whose `wire_api_choices` lacks it. Discovery on host `api.anthropic.com` uses Anthropic's native `GET /v1/models` (`x-api-key` + `anthropic-version`).
- `wire_api = "anthropic_messages"` makes the backend call `POST {endpoint minus a trailing /v1}/v1/messages` with `x-api-key` and `anthropic-version: 2023-06-01`. It is accepted for `openai`-kind providers whose preset (if any) lists it (the `anthropic` preset does) and refused for `azure_openai` and `mock`. Tool names are sent with every character outside `[A-Za-z0-9_-]` replaced by `_` (Anthropic rejects dots) and mapped back before a tool runs.
- `Provider` also carries `"max_output_tokens": number | null`, `"context_window": number | null` and `"capabilities": { "tools"?, "structured_output"?, "vision"?, "documents"?, "streaming"?: boolean }`. `POST` and `PATCH /ai/providers` accept all three. `max_output_tokens` is 16 to 1000000 and the longest answer one call may produce; `null` uses the platform default of 4096. `context_window` is 1024 to 10000000. The output limit cannot exceed the context window (422). `PATCH` with `null` clears a limit. An unset capability flag keeps its default (tools, structured output and streaming on; vision and documents off). `GET /api/v1/copilot/models` publishes the effective values per model, so the web app can show or hide attach and image controls.
- Every preset defaults to `wire_api = "chat_completions"`; the Responses API is offered per provider where the vendor documents it (`openai`, `azure-openai`, `openrouter`, `groq`, `xai`, `together`, `ollama`, `lm-studio`, `custom-openai-compatible`).
- `azure-openai` has `supports_discovery: false`: Azure's `/openai/v1/models` lists base models, not your deployments, and the `model` you send is a deployment name. The endpoint still answers for `kind = azure_openai` (header `api-key`), but its ids are base-model names.
- `lm-studio` has `api_key: "optional"` (not `none`): LM Studio can require a token. A keyless `openai` provider is accepted only for the local hosts `localhost`, `127.0.0.1`, `::1` and `host.docker.internal`.
- Discovery errors: 422 for invalid input or an SSRF refusal (the message names the address class, never the URL query), 502 `UPSTREAM` for transport/status failures, 504 `UPSTREAM_TIMEOUT` after 10 s. Every attempt past input validation writes `ai_provider.discover_models` with payload `{host, kind}`.
- `POST /ai/providers/{id}/test` calls the provider on its configured wire API (`POST {endpoint}/responses` or `/chat/completions`); `detail` names it, for example `completion succeeded (responses)`.
- Environment: `COPILOT_LM_WIRE_API=chat_completions|responses` (optional) sets the wire API of the env-configured provider and of the `env-default` row seeded from it.

### Audit
- `GET /audit?actor=&action=&limit=&cursor=` → items `{ "id", "actor_id", "action", "target_type", "target_id", "payload": object, "created_at" }`

## Run-time settings

`GET /settings` lists `relay`, `billing_service`, `web_search` and `mail_gateway`; `value` is null while the environment applies.
`PUT /settings/{key}` takes `{"value": {…}, "secret"?: "…", "clear_secret"?: bool}`; omit `secret` to keep the stored one.
`DELETE /settings/{key}` returns to the environment. Secrets are stored sealed with `ADMIN_SECRETS_KEY`, answered only
as `has_secret` and `secret_hint`, and never audited. Changes apply to the next request (web search within one sync
interval on other processes). A stored billing address never receives `BILLING_SERVICE_TOKEN` from the environment.

| key | value fields | secret |
|---|---|---|
| `relay` | `rate_per_min`, `concurrency`, `max_tokens`, `provider_code`, `model_allowlist` | none |
| `billing_service` | `url` (https, or http on localhost) | access token |
| `mail_gateway` | `url` (https, or http on localhost) | access token |
| `web_search` | `provider` (`brave` or `duckduckgo`) | Brave API key |

**Rotating `ADMIN_SECRETS_KEY`:** set the new key there and the old one in `ADMIN_SECRETS_KEY_PREVIOUS` (comma-separated),
restart, and once start-up has re-sealed the stored secrets remove the old one. `ADMIN_BASE_PATH` (build time) serves the
admin SPA under a sub-path.

## Local sign-in for the admin SPA

OAuth public PKCE client `ledgermind-admin-local`, redirect `http://localhost:5200/auth/callback`, audience `http://127.0.0.1:8001/control-plane/v1`, scopes `openid profile email platform:admin`. The SPA treats a 403 from `GET /me` as "not a platform administrator".

## Granting platform admin

The auth service does not gate app-defined scopes per user, so a token carrying `platform:admin` is not proof that the user is a platform operator. Core requires both the verified `platform:admin` scope and an **active** row in `global_catalog.platform_admins` for the token subject (a UUID; a non-UUID subject is always 403). The table is checked on every request; nothing is cached. There is no API for managing it yet; use SQL:

```sql
-- grant
INSERT INTO global_catalog.platform_admins (user_id, granted_by, note)
VALUES ('<uuid>', '<who>', '<why>')
ON CONFLICT (user_id) DO UPDATE SET revoked_at = NULL, granted_by = EXCLUDED.granted_by, note = EXCLUDED.note;

-- revoke
UPDATE global_catalog.platform_admins SET revoked_at = now() WHERE user_id = '<uuid>';
```

Keep at least one other active administrator before revoking your own row, since revocation takes effect on the next request.

## AI provider propagation

The default AI provider (DB default > environment > unbound) is applied by every `core` replica and by `core-worker`: once at startup and then every `ADMIN_PROVIDER_REFRESH_SECS` seconds (default 15, clamped 5..300), so a change made on one replica reaches the others without a restart. When the registry is empty at first boot, `core` imports the environment configuration as the default provider `env-default` (audit action `ai_provider.seed_from_env`, actor `system:bootstrap`); a provider that needs an API key is imported only when `ADMIN_SECRETS_KEY` is set.
