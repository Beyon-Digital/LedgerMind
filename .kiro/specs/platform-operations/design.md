# Design: platform operations

Requirements: `requirements.md`. Each part is designed by its owner; a part that is only a heading is not designed yet.

## Part A. AI model catalogue and pricing (owner: model-prices session)

### What exists (read on 2026-12-25)

- A provider row carries `model_ids` (the models a run may name; the first, or the Azure deployment, is the default), provider-wide limits and capability flags, and one price: `input_credits_per_1k`, `output_credits_per_1k`, `credit_multiplier`.
- `copilot::lm::LMSettings` is built from the default provider row and reaches every process through `admin::lm_sync`, which polls the row's `updated_at`. The run allow-list is `lm::catalog_model_ids(settings)`.
- `copilot::metering` prices by provider code only. A ledger row snapshots `rate_input`, `rate_output` and `multiplier`.
- A run's usage is `dsir::LmUsage` (prompt, completion and total tokens). It carries **no cached-token count**. The relay reads the upstream's raw `usage` object, which does.
- The relay sends every allowed name to one upstream model and always posts to `/chat/completions`.

### Approaches considered

**Where "published" lives.**

1. *The catalogue table is the truth and the run time reads it.* Every run start, every process and the relay would query `ai_models`, and a second propagation path would be needed beside `lm_sync`. Rejected: two sources for the allow-list, and more reads on the hot path.
2. *A stored flag kept equal to the provider row's `model_ids` by every Rust writer.* Provider create, update, the environment seed and any SQL fixture write `model_ids`; each would have to remember the catalogue. Rejected: one forgotten writer and the two disagree.
3. **Chosen: `model_ids` stays the published list, in order, and a database trigger keeps the catalogue's `published` flag equal to it.** The catalogue routes publish and hide by writing `model_ids` (and bumping `updated_at`), so the change reaches every process through the path that already exists, the run allow-list needs no new code, and an installation that never opens the catalogue behaves as before. The trigger also gives every listed id a catalogue row, so a price can be set on a model that was typed into the provider form.

**Where a price lives.**

1. *More columns on the provider row.* No history, and one price per provider is the problem being solved.
2. *A JSON price map on the model row with a history table written by trigger.* The current price and its history could disagree.
3. **Chosen: one append-only table of effective-dated rows; the price in force is a query.** Nothing is updated, so the history is the price. A trigger refuses `UPDATE` and `DELETE`, as on the credit ledger.

**How metering finds the price.** The ledger and the run record the provider *code* and the model id as text, so the lookup joins `ai_providers` (by code) to `ai_models` to the latest price row not after the instant. One statement returns the provider rates and the model price together; no cache, so a new price needs no propagation.

**Per-model multiplier.** A model price is the whole price: no multiplier applies to it (the snapshot records multiplier 1). The provider multiplier keeps applying to the provider's own rates.

**Scheduled refresh.** Not added. A refresh can retire a model, and an unattended one against a flaky model list could take a working model away from every workspace. It stays an operator action until there is a need.

**The relay and other wire APIs.** The relay passes the OpenAI chat-completions request and answer through unchanged. Speaking Responses or Anthropic Messages upstream means translating messages, tools and usage both ways, which is a larger change than this spec. The relay keeps chat completions and refuses a provider row set to another wire API.

### Data (catalog; migrations 000017 to 000019)

`global_catalog.ai_models` (000017):

| column | notes |
|---|---|
| `id` UUID PK | the id the routes use (a vendor id may hold `/` and `:`) |
| `provider_id` UUID | FK to `ai_providers`, `ON DELETE CASCADE` |
| `model_id` TEXT | as the vendor names it, 1 to 127 characters, no whitespace; unique per provider |
| `label` TEXT | 1 to 200 characters |
| `owned_by` TEXT, `vendor_created_at` TIMESTAMPTZ | from discovery, nullable |
| `context_window`, `max_output_tokens` INTEGER | nullable; same bounds as the provider row |
| `capabilities` JSONB | object; empty means "as the provider" |
| `source` TEXT | `discovery` or `manual` |
| `published` BOOLEAN | equals membership of the provider's `model_ids` (trigger) |
| `first_seen_at`, `last_seen_at`, `retired_at` TIMESTAMPTZ | `last_seen_at` and `retired_at` nullable |
| `created_at`, `updated_at` | |

A check keeps a retired model unpublished. The trigger `ai_providers_sync_models` (after insert or update of `model_ids`) inserts a `manual`, published row for every listed id that has none, publishes and un-retires a listed id, and unpublishes every row that is no longer listed. The migration backfills existing providers the same way.

`global_catalog.ai_model_prices` (000018), append-only:

| column | notes |
|---|---|
| `id` UUID PK | |
| `model_ref` UUID | the `ai_models.id`; no foreign key, so history outlives a deleted provider |
| `provider_code`, `model_id` TEXT | what the row priced, as text |
| `input_credits_per_1k`, `output_credits_per_1k` NUMERIC(20,6) | greater than 0, at most 1,000,000 |
| `cached_input_credits_per_1k` NUMERIC(20,6) | nullable; greater than 0 when set |
| `cost_currency` CHAR(3), `cost_input_per_1k`, `cost_output_per_1k`, `cost_cached_input_per_1k` NUMERIC(20,10) | the provider's own price, optional, not negative; a currency is required with any cost |
| `effective_at` TIMESTAMPTZ | never before `created_at` |
| `reason` TEXT, `set_by` TEXT, `confirmed_large_change` BOOLEAN, `created_at` | |

`global_catalog.ai_credit_ledger` (000019) gains `rate_cached_input` NUMERIC, `cached_prompt_tokens` BIGINT (default 0) and `price_id` UUID. `prompt_tokens` stays the whole prompt; `cached_prompt_tokens` is the part of it charged at the cached rate.

Margin: a price row holds what the model costs the platform in a currency and what it costs a person in credits. Margin in money needs what a credit sells for, which belongs to plans and credit packs (Part C); the rows give a console both numbers.

### Rules

- **Refresh** (`models::plan_refresh`, pure): given the catalogue rows and the vendor's list, the plan names the ids to add, to mark seen, to restore, to retire and to hold. It never names a deletion. A truncated or empty list retires nothing. Only `discovery` rows are retired; the default model and a provider's last published model are held.
- **Price in force** (`model_prices::in_force`, pure, and the same ordering in SQL): latest `effective_at` not after the instant, then latest `created_at`, then greatest `id`.
- **Setting a price** (`model_prices::decide`, pure): refuses a rate that is not positive, an effective time more than 60 seconds in the past (inside that grace it is stored as the server's now, so no row takes effect before it was written), and, without `confirm_large_change`, any rate whose change against the baseline is more than 50%: `|new - old| * 2 > old`. The baseline is the price in force at the new row's effective time; when the model has none, the provider's rates times its multiplier; when the provider has none either, there is nothing to compare and no confirmation is asked. A missing cached rate is compared as the input rate.
- **Charge** (`metering::charge`): `((prompt - cached) * input + cached * cached_rate + completion * output) / 1000 * multiplier`, rounded once to six places, half-even. `cached` is clamped to `0..=prompt`; with no cached tokens or no cached rate it is `metering::price`, which is unchanged.
- **Time of the run**: a run is priced at its start; a call without a run at the moment it is settled.
- **Cached tokens**: charged on relay calls, where the upstream reports `usage.prompt_tokens_details.cached_tokens` (or `prompt_cache_hit_tokens`). Chat and triggered runs get no cached count from `dsir`, so their cached tokens are charged as input tokens; the rate is stored and used the day the count is available.
- **Per-model limits** travel in `LMSettings` as one non-credential JSON parameter (`LEDGERMIND_PLATFORM_MODEL_META`), read by `LMSettings::for_model`, so a run on a model with its own limits uses them without a database read.

### Routes (`/api/v2/admin`, every one behind `AdminPrincipal`; every mutation audited in its transaction)

| Route | Does | Audit action |
|---|---|---|
| `GET /ai/providers/{id}/models` | the provider's catalogue, published first in order | |
| `POST /ai/providers/{id}/models` | add a model by hand | `ai_model.create` |
| `POST /ai/providers/{id}/models/refresh` | read the vendor's list into the catalogue | `ai_model.refresh` |
| `PATCH /ai/models/{id}` | label, limits, capability flags | `ai_model.update` |
| `POST /ai/models/{id}/publish` | publish; `make_default` puts it first | `ai_model.publish` |
| `POST /ai/models/{id}/hide` | stop publishing | `ai_model.hide` |
| `POST /ai/models/{id}/restore` | clear the retired mark | `ai_model.restore` |
| `POST /ai/models/{id}/prices` | set a price | `ai_model.price_set` |
| `GET /ai/models/{id}/price` | the price in force (`?at=`) | |
| `GET /ai/models/{id}/prices` | history, newest first | |
| `PUT`/`DELETE /settings/credits` | credit settings | `setting.update` / `setting.delete` |

Shapes and refusal codes are in `docs/admin/api-contract.md` ("AI model catalogue and prices").

### Correctness properties

Each is one property test of at least 100 cases with no deadline.

- **Property 1**: with no model price, the charge for any token counts, cached count and provider rates equals `metering::price` for those tokens and rates. Validates 2.8, 3.1.
- **Property 2**: a price change is held exactly when some rate moves by more than 50% and the request does not confirm it; a move of exactly 50% is accepted; a confirmed change is always accepted. Validates 2.6.
- **Property 3**: the price in force at an instant is the row with the latest effective time not after it, the last written among equals, and none when every row is later. Validates 2.7.
- **Property 4**: for any sequence of price requests, accepted or refused, every row already in the history is unchanged afterwards, an accepted request adds exactly one row and a refused one adds none; no accepted row has a rate that is not positive or an effective time before it was written. Validates 2.3, 2.4, 2.5.
- **Property 5**: a refresh plan keeps every model, adds exactly the unseen ids as unpublished, retires only unretired discovery models missing from a complete non-empty list, never the default or the last published model, and names no price row. Validates 1.2 to 1.6, 2.10.
- **Property 6**: cached tokens charged at the input rate cost what `metering::price` says; a cached count above the prompt counts as the whole prompt; a cheaper cached rate never raises the charge. Validates 3.3.
- **Property 7**: for each credit setting the stored value wins over the environment and the environment over the default; no input yields a negative amount. Validates 6.2, 6.3.
- **Property 8**: the published list names every catalogue model once, exactly one is the default, it is first, and it is the model a run with no selector gets. Validates 4.1.
- **Property 9**: an allowed relay name maps to the setting's model, else the catalogue model of that name, else the provider's default; the same inputs always give the same model. Validates 5.1.

Database behaviour (the trigger, append-only prices, the routes, the access check, the audit rows, the ledger snapshot) is proved in `apps/core/tests-container/tests/admin_ai_models.rs`; the relay in `tests-container/tests/relay_provider_row.rs`.

## Part B. The operator platform (owner: model-prices session)

### What exists (read on 2026-12-25)

- One gate for every admin route: the `AdminPrincipal` extractor (`admin/auth.rs`), a token scope plus an active `platform_admins` row. Every operator may do everything.
- Core never holds sessions. It sees verified tokens, some naming a `session_id`, and refuses the ids listed in `revoked_access_tokens`.
- `ai_credit_accounts` is one balance per person; `ai_credit_ledger` rows name the person, and already the workspace.
- A firm's person on a client holds an ordinary `tenant_assignments` row marked with `firm_id`.
- Worker heartbeats and the job queue live in each workspace's own schema.
- `account_entitlements` holds what the billing interface set. `cloud_workspace` is the only entitlement core acts on.

### Approaches considered

**Enforcing roles.** (1) A check in each handler: one forgotten check is a hole. (2) A role type per handler (`OperatorPrincipal`, `OwnerPrincipal`): safe, but the whole policy is spread over fifteen files. (3) **Chosen: one table of route and role (`admin/roles.rs`), read by the extractor every admin route already goes through.** A change route missing from the table is owners only, and a unit test fails when the router has a change route the table does not name.

**Firm pools.** (1) One accounts table for people and firms, keyed by a new account id: tidy, but it renames the key of a live table and of an append-only ledger, and breaks an older binary during a rolling release. (2) A separate ledger for pools: a run's charge, the usage rollup and the retry rule would each need two reads. (3) **Chosen: a table of pools beside the personal accounts, and one nullable column on the one ledger naming the pool that paid.** Additive, and "who paid" is one column. `user_id` stays the person who made the call.

**A person's sessions.** (1) Ask the auth service: it offers core no such route. (2) **Chosen: record the sessions core sees**, at most once in five minutes per session and process, off the request path. Core can only list and end sessions it has seen; `docs/admin/api-contract.md` says so.

**Health.** Read per request with short time limits, not collected in the background: nothing to go stale, and it costs nothing when nobody looks.

### Data (catalog; migrations 000020 to 000024)

| Migration | Adds |
|---|---|
| 000020 `operator_roles` | `platform_admins.role` (`owner`, `operator`, `support`, `viewer`; default `owner`, so existing rows keep their power) and `granted_at` |
| 000021 `admin_credit_keys` | one row per idempotency key of an operator's credit change: account kind and id, amount, the ledger row it made |
| 000022 `account_sessions` | session id, person, client, first and last seen, revoked at and by |
| 000023 `firm_credit_pools` | `firm_credit_pools` (firm, balance, monthly limit, low-balance mark) and `ai_credit_ledger.pool_firm_id` |
| 000024 `plan_entitlements` | plan, entitlement key, value as text |

### Rules

- **Role needed** (`roles::required`): reads and `POST /session/revoke` need viewer; activating, deactivating and signing out a person need support; `/admins`, `/settings` and changes to an AI provider (which holds a key) need owner; the other known changes need operator; anything unknown needs owner.
- **Operator changes** (`admins::decide`, pure): refuses revoking yourself, revoking or lowering the last owner, and an operator already revoked. The handler holds a table lock, so two owners revoking each other cannot both succeed.
- **Ending a session** writes its id to `revoked_access_tokens` with no expiry. The auth service does not know, and could mint further tokens for that session, so a short row would let it come back. Signing in again makes a new session.
- **Who pays** (`metering::payer_for`): the pool of the firm on the caller's `tenant_assignments` row for that workspace, when the firm and its attachment are active and the firm has a pool; otherwise the person. Decided at the check before a run and again when it is settled. A later adjustment goes to whichever account paid the debit.
- **Pool refusal** (`metering::pool_blocked`): the personal rule, or a monthly limit reached. A month is a calendar month in UTC.
- **Plan entitlements**: `GET /entitlements` marks each with `enforced`, because core acts on `cloud_workspace` only. Seats, client workspaces and included credits are recorded for the console and the billing side; nothing here limits or grants them yet. An account has a plan's entitlements when it owns a workspace whose subscription to that plan is not cancelled, and `has_entitlement` answers the same way the route does.

### Correctness properties

- **Property 10**: a role may make a change exactly when it is at or above the role the table names; every role may read; a route the table does not name is open to owners only. Validates 8.2 to 8.5.
- **Property 11**: from any set of operators with an owner, any sequence of accepted changes leaves at least one active owner, and no accepted change is a self-revoke. Validates 8.8.
- **Property 12**: a health state is `ok` only when every sampled workspace answered, `down` only when none did, and `degraded` otherwise; no detail holds a workspace name or id. Validates 11.1 to 11.3.
- **Property 13**: for any sequence of client work, other work and pool adjustments, each pool's balance equals the sum of its ledger rows, each person's balance equals the sum of theirs, and every charge names its person. Run against Postgres. Validates 12.1, 12.2, 12.5, 12.7.
- **Property 14**: with no monthly limit a pool is refused exactly when a personal account with the same balance would be; with one, also when the month's use has reached it; never when enforcement is off or the call is unpriced. Validates 12.4.
- **Property 15**: a plan's entitlements are accepted exactly when every key is known, appears once and has a value of its kind; what is accepted reads back the same. Validates 13.2, 13.3.

Routes, the access check, idempotent adjustments, reasons in the audit rows and sessions are proved in `apps/core/tests-container/tests/admin_operations.rs`.

## Part C. AI records and moderation (owner: AI records session)

### What exists (read on 2026-12-25)

- Eight places call a model: chat and automation turns, the summary fold, suggestions, bank matches, the older chat, two kinds of document reading, and live evals. All of them end in three completion calls in one file of the vendored `dsir` client.
- The relay is separate: it forwards raw JSON and stored nothing.
- `SecretBox` (AES-256-GCM, associated data, retired keys) under `ADMIN_SECRETS_KEY` seals operator secrets and can be rotated. `FINANCE_SECRETS_KEY` seals bank details and cannot. A local installation has neither.
- Chat text is already stored in `ai_messages`, in the clear, and streams to the screen as it arrives.

### Approaches considered

**Where to record.** (1) At each call site: exact prompts are not visible there (`dsir` builds them), and the next site somebody adds is not recorded. (2) A wrapper type around the client: the same problem one level up, and `dsir` keeps a process-wide client. (3) **Chosen: an observer inside the vendored client, at its three completion calls.** It sees exactly what is sent and what returns, retries included. Who asked travels in a task-local value set around each call site; a call with none is refused while recording is required, so a forgotten site fails loudly instead of leaving a gap.

**Where records live.** (1) One catalog table: every workspace's prompts beside each other. (2) **Chosen: the workspace's own schema**, so isolation, dedicated databases and deletion work as they do for its books. Relayed calls belong to no workspace here and live in the catalog under the account.

**Which key.** (1) `FINANCE_SECRETS_KEY`: has no rotation, and losing it would then lose more. (2) `ADMIN_SECRETS_KEY` directly on each record: rotating it would mean re-encrypting every record. (3) **Chosen: a random key per workspace (and per relay account), sealed by `ADMIN_SECRETS_KEY`.** Rotation re-seals the keys only, and destroying one key makes one workspace's records unreadable for good. A local installation makes its own master key in its data folder.

**When a record cannot be written.** Refuse (the instruction), with one distinction. If no master key was ever set up, nothing can be recorded and refusing would turn AI off on every development machine and every self-hosted server that configures its model by environment; there, calls go on, health says `ai_records` is down, and choosing `required` makes them refuse. A key that is set but broken always refuses.

**Checking content.** (1) A word list: poor, and in one language. (2) Asking the chat model: slow, costly, and the text goes through a second prompt. (3) **Chosen: the OpenAI-compatible `/moderations` call**, on the AI provider row an operator names (code `moderation` by default), which returns a score per category. Off by default, because it sends text to that provider.

### Data

Tenant migration 000431: `ai_call_records` (request and answer sealed, who, what for, model, tokens, status `ASKED`, `ANSWERED`, `FAILED` or `BLOCKED`), `ai_record_events` (append-only: viewed, exported, reported, retention changed, purged, opened by an operator), `ai_record_policy` (one row: the workspace's period, the last purge). A trigger allows one change to a record, from `ASKED`, that leaves the request alone, and a delete only inside the purge's transaction.

Catalog migrations: 000033 `ai_record_keys`; 000034 `relay_call_records` and `relay_record_purge`; 000035 `moderation_items` and `moderation_notes`; 000036 `ai_blocks`.

A record left at `ASKED` is a call that never finished: the process stopped, or the person cancelled.

### Rules

- **What is recorded** (`policy`, pure): the stored mode and the state of the master key give record-or-refuse, record-if-possible, skip, or refuse.
- **An answer that cannot be recorded** is tried three times, then the call fails with `ai_record_unavailable`. In a chat the text may already have streamed; the run still fails, and its text is in the conversation's own events.
- **Files** become `{type, bytes, sha256}`; tool definitions become their names and one digest.
- **Order for a call**: blocked person, then the request is recorded, then checked, then sent; the answer is checked, then recorded with the outcome, then returned.
- **Block for answers** turns streaming off for the call: the text is sent to the screen in one piece after it passed.
- **Flag** checks run after the call has gone on, so they add no delay.
- **Who may read** (`access`, pure): `COMPANY_OWNER` and `EXTERNAL_AUDITOR` see all of the workspace's records, everybody else their own. On local books the one local person is the owner.
- **Purge** runs in the worker lane `ai.records_purge`, at most every six hours per workspace, in batches. The relay's records are purged by whichever worker takes that turn, with a row in the operators' audit log.

### Limits, stated

- The `ai_messages` chat history stays unencrypted, as before; this part adds records, it does not move the chat.
- Redacting a document does not reach records made before: they leave with the retention period.
- An operator with the database and the master key can read records outside these routes. The routes are audited; that access is not.

### Correctness properties

- **Property 16**: a record opens only with its own workspace's key, its own id and its own side (request or answer), and gives back exactly what was stored. Validates 14.1, 14.4.
- **Property 17**: recording is skipped only when an operator chose so or no key was ever set up; with a broken key, or `required` and no key, calls are refused. Validates 14.5, 14.6.
- **Property 18**: after files are taken out, no file content remains and every other text is unchanged, text that only looks like a file included. Validates 14.1, 14.3.
- **Property 19**: the period used is never below the platform's minimum, and is the workspace's own when that is allowed. Validates 15.1, 15.2.
- **Property 20**: a person sees another person's record exactly when their role is owner or external auditor. Validates 16.1.
- **Property 21**: a check flags exactly the categories that have a threshold and a score at or above it. Validates 17.2.
- **Property 22**: a check of a relayed request reads every text of every message, whatever role the message claims. Validates 17.5.

The database trigger, the relay, the routes, the audit rows, the purge and the queue are proved in `apps/core/tests-container/tests/ai_records.rs`; the relay's own test asserts that its text is stored sealed.
