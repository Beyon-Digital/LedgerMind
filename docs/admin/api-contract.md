# Super-user admin API contract (v1)

Single source of truth shared by `apps/core` (`src/admin/`) and `apps/admin` (SPA). Change it here first.

## Conventions

- Base path: `/api/v2/admin`. Every route requires a bearer token whose verified scopes include **`platform:admin`**. No tenant header; the caller is a platform operator, not a tenant member.
- 401 `UNAUTHENTICATED` for a missing/invalid token. 403 `FORBIDDEN` when the token lacks `platform:admin` **or** its subject is not an active row of `global_catalog.platform_admins`, or the account is deactivated (the response never says which; see "Granting platform admin"). Error body everywhere: `{"error":{"code":"...","message":"..."}}`. Other codes: `NOT_FOUND` (404), `INVALID` (422), `CONFLICT` (409), `DEPENDENCY_UNAVAILABLE` (503, a workspace database did not answer within 5 seconds; retry). A refusal a console has to act on has its own code and adds `"details": object` to the error (the codes are listed with their routes).
- Money is an exact decimal **string with exactly 4 fractional digits** (`"499.0000"`), never a JSON number. Timestamps are ISO-8601 UTC with `+00:00`.
- Lists are cursor-paged: `?limit=` (default 50, max 200) and `?cursor=` (opaque string); response `{ "items": [...], "next_cursor": string | null }`.
- Every mutation writes one row to `global_catalog.admin_audit_log` (actor, action, target, redacted payload) in the same transaction. Secrets are never logged or returned.
- Mutations are plain JSON bodies; unknown fields are rejected (422).

## Endpoints

### Identity
- `GET /me` → `{ "subject": string, "scopes": string[], "role": "viewer"|"support"|"operator"|"owner", "capabilities": string[] }`. A capability is listed only when all of its routes exist in this core: `model_prices`, `admin_roles`, `user_sessions`, `system_health`, `credit_pools`, `plan_entitlements`, `mutation_reasons` ("Reasons" below), `credit_grant_idempotency` (the key on `POST /users/{id}/credits`), `moderation`.

### Operator roles
Each role includes the one before it. Every read is open to every role.

| Role | May also change |
|---|---|
| `viewer` | nothing (it may revoke its own session) |
| `support` | activate, deactivate and sign out a person |
| `operator` | tenants, subscriptions, credits, credit pools, plans, prices, plan entitlements, models and model prices, moderation items and a person's AI access; may test a provider and discover models |
| `owner` | operators (`/admins`), platform settings, content-check settings, and creating, changing, deleting or choosing the default AI provider |

A change the role may not make is 403 `FORBIDDEN` with a sentence to show and `details: { "role", "needed" }`; the other 403 (not an operator) has no `details`. The table is `apps/core/src/admin/roles.rs`.

- `GET /admins` → `{ "items": Admin[] }`, active ones first. `Admin = { "user_id", "email": string|null, "role", "granted_by", "granted_at", "revoked_at": string|null, "note": string|null }`. `granted_at`, `granted_by` and `note` describe the present role. Not paged.
- `POST /admins` `{ "user_id", "role", "reason" }` → Admin. Adds an operator, brings a revoked one back, or changes a role. 404 for an unknown person; 409 `CONFLICT` when it would lower the last owner.
- `POST /admins/{user_id}/revoke` `{ "reason" }` → Admin. 409 `CONFLICT` for yourself, the last owner, or someone already revoked; 404 for someone who never was an operator.
- Audit actions: `admin.grant`, `admin.revoke`.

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
- `POST /users/{id}/deactivate` / `POST /users/{id}/activate` `{ "reason": string }` → user item. Platform operators cannot deactivate themselves (409). Deactivating an operator also ends their operator access until they are activated again, so only an `owner` may do it (403), and the last owner who can act cannot be deactivated (409).

### A person's credits
- `GET /users/{id}/credits?limit=&cursor=` → `{ "balance", "unit": "credits", "enforced": boolean, "recent": CreditEntry[], "next_cursor" }`. `CreditEntry = { "id", "at", "kind": "GRANT"|"DEBIT"|"REFUND"|"ADJUST"|"SIGNUP", "amount" (signed), "balance_after", "run_id", "conversation_id", "purpose", "model_id", "prompt_tokens", "completion_tokens", "cached_prompt_tokens", "priced", "memo" }`; credits have six places. What a firm's pool paid for is not in this list.
- `POST /users/{id}/credits` `{ "amount": "50.0", "memo"?, "idempotency_key"? }` → `{ "balance", "unit", "entry": CreditEntry, "replayed": boolean }`. With a key, the same key, person and amount answers the first result (its balance then, not now) with `replayed: true`; any other use of the key is 409 `CONFLICT`.

### A person's sessions
Core issues no sessions. It lists the ones it has seen a token of since this was built, noted at most every 5 minutes, and it cannot end one it has never seen: to shut a person out completely, deactivate them.

- `GET /users/{id}/sessions` → `{ "items": [{ "session_id", "client": string|null, "created_at" (first seen), "last_seen_at", "revoked_at": string|null }] }`, the last 100.
- `POST /users/{id}/sessions/revoke` `{ "session_id": string|null, "reason" }` → `{ "revoked": number }`. `null` ends all of them. 0 when they were already ended; 404 for a session that is not theirs. Core refuses the session's tokens from the next request, for good; signing in again makes a new session. Audit: `user.sessions_revoke`, with fingerprints only.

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

### AI model catalogue and prices

One catalogue row per provider and model. The models a provider **publishes** are exactly its `model_ids`, in order: the catalogue routes change that list, and editing `model_ids` on the provider changes the catalogue. Workspaces can only run published models. Rates and costs are decimal **strings** in and out (a JSON number is refused).

`Model = { "id": uuid, "provider_id", "provider_code", "model_id": string (the vendor's name), "label", "owned_by": string|null, "vendor_created_at": string|null, "context_window": number|null, "max_output_tokens": number|null, "capabilities": { "tools"?, "structured_output"?, "vision"?, "documents"?, "streaming"?: boolean }, "source": "discovery"|"manual", "published": boolean, "is_default": boolean, "first_seen_at", "last_seen_at": string|null, "retired_at": string|null, "price": Price|null (the model's own price in force now), "created_at", "updated_at" }`. A `null` limit and an absent flag mean "as the provider".

`Price = { "id", "model_ref": uuid (Model.id), "provider_code", "model_id", "input_credits_per_1k": "5", "output_credits_per_1k": "13.5", "cached_input_credits_per_1k": string|null, "cost": { "currency": "USD", "input_per_1k": string|null, "output_per_1k": string|null, "cached_input_per_1k": string|null } | null, "effective_at", "reason", "set_by", "confirmed_large_change": boolean, "created_at" }`.

- `GET /ai/providers/{id}/models?published=&retired=` → `{ "provider": { "id", "code", "kind", "default_model_id": string|null }, "items": Model[] }`: published models first in served order, then the rest by id. Not paged.
- `POST /ai/providers/{id}/models` `{ "model_id", "label"?, "owned_by"?, "context_window"?, "max_output_tokens"?, "capabilities"?, "publish"?: boolean }` → 201 Model. 409 `CONFLICT` when the provider already has that id.
- `POST /ai/providers/{id}/models/refresh` (no body) → `{ "host", "truncated": boolean, "listed": number, "seen": number, "added": string[], "restored": string[], "retired": [{ "model_id", "was_published": boolean }], "held": [{ "model_id", "reason": "default_model"|"last_published_model" }], "retire_skipped": "truncated"|"empty"|null, "skipped": number }`. Uses the provider's own endpoint and stored key. New models arrive unpublished. A discovered model the vendor no longer lists is retired and stops being served; one added by hand is left alone; `held` models are gone from the vendor's list but still served, so publish another and hide them. `skipped` counts ids over 127 characters. Errors as for discovery: 422 `INVALID` (a `mock` provider, no stored key), 502 `UPSTREAM`, 504 `UPSTREAM_TIMEOUT`; 409 `CONFLICT` when the endpoint was edited meanwhile. For Azure the vendor lists base models, not deployments: publish only names you have deployed.
- `PATCH /ai/models/{id}` `{ "label"?, "context_window"?: number|null, "max_output_tokens"?: number|null, "capabilities"? }` → Model. Limits have the provider's bounds; `null` clears one; `capabilities` replaces the whole object.
- `POST /ai/models/{id}/publish` `{ "make_default"?: boolean }` (body optional) → Model. `make_default` puts it first, so a run that names no model gets it (for Azure it becomes the deployment). 409 `MODEL_RETIRED` with `details.model_id`: restore it first. A provider publishes at most 50 models (422).
- `POST /ai/models/{id}/hide` → Model. 409 `LAST_PUBLISHED_MODEL` when it is the provider's only one. Hiding the default makes the next one the default.
- `POST /ai/models/{id}/restore` → Model, unpublished and from then on `source: "manual"`, so a refresh does not retire it again.
- `PATCH /ai/providers/{id}` also answers 409 `MODEL_RETIRED` when `model_ids` newly lists a retired model.
- `POST /ai/models/{id}/prices` `{ "input_credits_per_1k", "output_credits_per_1k", "cached_input_credits_per_1k"?, "cost"?: { "currency", "input_per_1k"?, "output_per_1k"?, "cached_input_per_1k"? }, "effective_at"?: RFC 3339 (default now), "reason", "confirm_large_change"?: boolean }` → 201 Price. Always adds a row; a price cannot be edited or removed, so correct one by setting another. Refusals:
  - 422 `PRICE_NOT_POSITIVE`, `details: { "field" }`.
  - 422 `PRICE_IN_PAST`, `details: { "effective_at", "now" }`. Up to 60 seconds in the past is taken as now.
  - 409 `PRICE_CHANGE_NEEDS_CONFIRMATION`, `details: { "compared_with": "model"|"provider", "changes": [{ "rate": "input_credits_per_1k"|"output_credits_per_1k"|"cached_input_credits_per_1k", "old", "new" }], "confirm_with": { "confirm_large_change": true } }`: some rate moves by more than 50% (exactly 50% passes). Show the changes and send the same body again with `confirm_large_change: true`. The comparison is with the price in force when the new one takes effect; a first price is compared with the provider's rates times its multiplier, and with nothing when the provider has none.
  - 422 `INVALID` for anything malformed (more than 6 decimal places, over 1000000, a missing reason, a cost without a currency).
- `GET /ai/models/{id}/price?at=` → `{ "model": { "id", "provider_id", "provider_code", "model_id" }, "at", "source": "model"|"provider"|"none", "price": Price|null, "effective": { "input_credits_per_1k": string|null, "output_credits_per_1k": string|null, "cached_input_credits_per_1k": string|null, "credit_multiplier" } | null, "scheduled": Price[] }`. `effective` is what a call is charged with; `scheduled` are later prices, soonest first.
- `GET /ai/models/{id}/prices?limit=&cursor=` → a page of Price, the last written first.
- An unknown model or provider id is 404 `NOT_FOUND`. Audit actions: `ai_model.create`, `ai_model.refresh` (target: the provider; host, counts and retired ids), `ai_model.update`, `ai_model.publish`, `ai_model.hide`, `ai_model.restore`, `ai_model.price_set`.

### Firm credit pools
A pool belongs to an accounting firm. A call by a firm's person in one of that firm's client workspaces draws on the pool; every other call draws on the person's own account. A firm has a pool from the first adjustment or limits change; until then its people's client work is charged to them.

`Pool = { "firm_id", "firm_name", "balance", "monthly_limit": string|null, "used_this_month", "low_balance_at": string|null, "updated_at": string|null }`, credits with six places. A month is a calendar month in UTC.

- `GET /credit-pools?search=&limit=&cursor=` → a page of Pool.
- `GET /firms/{id}/credit-pool?limit=&cursor=` → Pool plus `"recent": CreditEntry[]` and `"next_cursor"`. `CreditEntry` is as in `/users/{id}/credits` plus `"user_id": string|null` (null on an operator's adjustment) and `"tenant_id": string|null`. A firm with no pool answers zeros and `updated_at: null`. 404 for an unknown firm.
- `GET /firms/{id}/credit-pool/usage?limit=&cursor=` → `{ "items": [{ "tenant_id", "tenant_name": string|null, "used_this_month" }], "next_cursor" }`, the most used first.
- `POST /firms/{id}/credit-pool/adjust` `{ "amount": "-5.5", "reason", "idempotency_key" }` → `{ "entry": CreditEntry, "balance", "replayed": boolean }`. The same key, firm and amount answers the first result with `replayed: true`; any other use of the key is 409 `CONFLICT`.
- `PUT /firms/{id}/credit-pool/limits` `{ "monthly_limit": string|null, "low_balance_at": string|null, "reason" }` → Pool. Send both. At the monthly limit calls are refused as out of credits; `low_balance_at` is only a mark for the console.
- Audit actions: `credit_pool.adjust`, `credit_pool.limits`.

### Entitlements
- `GET /entitlements` → `{ "items": [{ "key", "label", "description", "kind": "flag"|"limit", "enforced": boolean }] }`. `enforced: false` means core records it and does not act on it yet: today only `cloud_workspace` is acted on. `included_monthly_credits`, `seats` and `client_workspaces` grant and limit nothing.
- `GET /plans/{id}/entitlements` → `{ "plan_id", "items": [{ "key", "value": true | string }] }`
- `PUT /plans/{id}/entitlements` `{ "items": [{ "key", "value" }], "reason" }` → the same. Replaces the whole set; leave a flag out to remove it. 422 `UNKNOWN_ENTITLEMENT` with `details.key`; 422 `INVALID` naming the key for a wrong value or a repeated key. `seats` and `client_workspaces` are whole numbers as text, `included_monthly_credits` a decimal as text. Audit: `plan.entitlements`.
- `GET /accounts/{id}/entitlements` → `{ "items": [{ "key", "value", "source": "plan"|"billing"|"grant", "expires_at": string|null, "plan_code": string|null, "tenant_id": string|null }] }`, one item per source. A plan counts for the owner of the workspace subscribed to it. `billing` was set by a registered billing principal, `grant` by anything else.

### Health
- `GET /health` → `{ "checked_at", "components": [{ "name", "state": "ok"|"degraded"|"down"|"unknown", "detail", "since" }] }`, always 200. Names: `catalog_database`, `workspace_databases`, `worker`, `job_queue`, `ai_provider`, `ai_records`, `secrets_key`, `billing_service`. It asks up to 100 workspaces and answers within about 11 seconds. `since` is when the answering process first saw that state, so it restarts with the process and may differ between replicas. `ai_provider` says whether a model is set up; it does not call the vendor (`POST /ai/providers/{id}/test` does).

### Moderation
How recording, checks and refused calls work: `docs/finance-os/operations/ai-records.md`.

`Item = { "id", "status": "open"|"dismissed"|"actioned", "source": "auto"|"report", "surface": "prompt"|"answer", "categories": [{ "name", "score": "0.9" }], "tenant_id": string|null, "tenant_name": string|null, "user_id": string|null, "report_reason": string|null, "recorded": boolean, "created_at", "resolved_at": string|null, "resolved_by": string|null, "resolution_reason": string|null }`. `tenant_id` is null for a relayed call. `recorded: false` means no text was kept.

- `GET /moderation/items?status=&source=&limit=&cursor=` → a page of Item. Never the text.
- `GET /moderation/items/{id}` → Item plus `"notes": [{ "id", "created_at", "created_by", "note" }]`.
- `POST /moderation/items/{id}/open` `{ "reason" }` → Item plus `"excerpt": string` (at most 4,000 characters) and `"excerpt_available": boolean`. False, with an empty excerpt, when the call was not recorded or its record is no longer kept. Audited as `moderation.item_open` before the text is read, and written to the workspace's own event log.
- `POST /moderation/items/{id}/resolve` `{ "status": "dismissed"|"actioned", "reason" }` → Item. 409 `CONFLICT` when already resolved.
- `POST /moderation/items/{id}/notes` `{ "note" }` → 201 `{ "notes": Note[] }`. At most 2,000 characters; also on a resolved item.
- `GET /moderation/settings` → `{ "prompt_mode", "answer_mode": "off"|"flag"|"block", "thresholds": { name: "0" to "1" }, "provider_code" }`.
- `PUT /moderation/settings` the same plus `"reason"` → the settings. The whole value is replaced; `provider_code` left out is `moderation`. 422 when a check is on with no threshold, or its provider does not exist, is turned off or has no usable key.
- `GET /users/{id}/ai-access` → `{ "user_id", "blocked": boolean, "blocked_at", "blocked_by", "reason" }`.
- `PUT /users/{id}/ai-access` `{ "blocked": boolean, "reason" }` → the same. Applies to the person's next model call, relayed calls included.
- Audit actions: `moderation.item_open`, `moderation.item_resolve`, `moderation.item_note`, `moderation.settings`, `user.ai_block`, `user.ai_allow`.

### Reasons
These accept an optional `"reason"` (at most 500 characters), written to the audit row: every change to AI providers, models, plans, prices, settings and a workspace's subscription. Where a route takes no other body, send `{ "reason": "..." }` or nothing.

### Audit
- `GET /audit?actor=&action=&limit=&cursor=` → items `{ "id", "actor_id", "action", "target_type", "target_id", "payload": object, "created_at" }`

## Run-time settings

`GET /settings` lists `relay`, `billing_service`, `web_search`, `mail_gateway`, `credits` and `ai_records`; `value` is null while the environment applies.
Each item also says `"environment_set": boolean`: whether the environment of the answering process supplies anything for it (never what). Beside
`items`, `"secrets_key": { "set": boolean, "usable": boolean }` is about `ADMIN_SECRETS_KEY`.
`PUT /settings/{key}` takes `{"value": {…}, "secret"?: "…", "clear_secret"?: bool, "reason"?: "…"}`; omit `secret` to keep the stored one.
`DELETE /settings/{key}` returns to the environment. Secrets are stored sealed with `ADMIN_SECRETS_KEY`, answered only
as `has_secret` and `secret_hint`, and never audited. Changes apply to the next request (web search within one sync
interval on other processes). A stored billing address never receives `BILLING_SERVICE_TOKEN` from the environment.

| key | value fields | secret |
|---|---|---|
| `relay` | `rate_per_min`, `concurrency`, `max_tokens`, `provider_code`, `model_allowlist`, `model_map` (allowed name to upstream model id, at most 20) | none |
| `billing_service` | `url` (https, or http on localhost) | access token |
| `mail_gateway` | `url` (https, or http on localhost) | access token |
| `web_search` | `provider` (`brave` or `duckduckgo`) | Brave API key |
| `credits` | `signup_grant`, `min_reserve` (decimal strings, not negative, at most 6 places), `enforce` (boolean) | none |
| `ai_records` | `mode` (`required`, `when_possible`, `off`), `retention_days`, `min_retention_days` (whole numbers) | none |

For `credits` each field stands alone: one left out keeps its environment variable (`AI_CREDITS_SIGNUP_GRANT`,
`AI_CREDITS_MIN_RESERVE`, `AI_CREDITS_ENFORCE`) or default. `PUT` replaces the whole `value`, so send every field you want
to keep. Its answer adds `"effective": { "signup_grant", "min_reserve", "enforce" }`, the values in force.
`ai_records` has no environment variables; its `"effective"` is `{ "recording": "required"|"when_possible"|"not_recording"|"refusing_calls",
"retention_days", "min_retention_days" }`.

**Rotating `ADMIN_SECRETS_KEY`:** set the new key there and the old one in `ADMIN_SECRETS_KEY_PREVIOUS` (comma-separated),
restart, and once start-up has re-sealed the stored secrets remove the old one. `ADMIN_BASE_PATH` (build time) serves the
admin SPA under a sub-path.

## Local sign-in for the admin SPA

OAuth public PKCE client `ledgermind-admin-local`, redirect `http://localhost:5200/auth/callback`, audience `http://127.0.0.1:8001/control-plane/v1`, scopes `openid profile email platform:admin`. The SPA treats a 403 from `GET /me` as "not a platform administrator".

## Granting platform admin

The auth service does not gate app-defined scopes per user, so a token carrying `platform:admin` is not proof that the user is a platform operator. Core requires both the verified `platform:admin` scope and an **active** row in `global_catalog.platform_admins` for the token subject (a UUID; a non-UUID subject is always 403). The table is checked on every request; nothing is cached.

**The first owner** is made with SQL, once per installation, by someone with access to the catalog database. The person must have signed in once, so that they have an account:

```sql
INSERT INTO global_catalog.platform_admins (user_id, granted_by, note, role)
VALUES ('<uuid>', '<who>', 'first owner', 'owner')
ON CONFLICT (user_id) DO UPDATE SET revoked_at = NULL, role = 'owner', granted_by = EXCLUDED.granted_by,
  note = EXCLUDED.note, granted_at = now();
```

After that, owners manage operators through `/admins`, which is audited and always keeps an owner. The same statement recovers an installation whose owners have all lost their accounts. Operators that existed before roles are owners: lower the ones that need less.

## AI provider propagation

The default AI provider (DB default > environment > unbound) is applied by every `core` replica and by `core-worker`: once at startup and then every `ADMIN_PROVIDER_REFRESH_SECS` seconds (default 15, clamped 5..300), so a change made on one replica reaches the others without a restart. When the registry is empty at first boot, `core` imports the environment configuration as the default provider `env-default` (audit action `ai_provider.seed_from_env`, actor `system:bootstrap`); a provider that needs an API key is imported only when `ADMIN_SECRETS_KEY` is set.
