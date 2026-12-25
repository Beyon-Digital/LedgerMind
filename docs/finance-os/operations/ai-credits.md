# AI credits and usage metering

Every model call the platform makes for a person is priced in **credits**,
recorded in an append-only ledger, and taken from that person's balance. This
page is the operator's reference: units, the formula, enforcement, grants, who
is billed for automation runs, and the ledger fields.

## Units

A credit is an exact decimal held as `NUMERIC(20,6)` and rendered with exactly
six fractional digits (`"123.450000"`). It is not money and never passes through
a binary float. Balances are per user account, across workspaces, in
`global_catalog.ai_credit_accounts`.

## Formula

```
credits = ( prompt_tokens / 1000  * input_credits_per_1k
          + completion_tokens / 1000 * output_credits_per_1k )
          * credit_multiplier
```

Rounded once, half-even, to six places, per run (the tokens of all the run's
model calls, including the rolling-summary fold it triggered).

**Which rates.** A model's own price in force, when it has one, and otherwise the
provider row's rates and multiplier (`input_credits_per_1k`,
`output_credits_per_1k` as decimal strings, `credit_multiplier` in (0, 1000],
default `"1"`). A provider is priced when either rate is set. With neither, a
call costs 0 and its ledger row carries `priced = false`. An installation that
sets no model price is charged exactly as before model prices existed.

## Model prices

Set a price per model with `POST /api/v2/admin/ai/models/{id}/prices` (shapes and
refusal codes: `docs/admin/api-contract.md`). A model price is the whole price:
the provider's multiplier does not apply to it.

* Prices are effective-dated and append-only (`global_catalog.ai_model_prices`).
  A change adds a row; correct a mistake by setting another price. The price in
  force is the latest one whose `effective_at` has passed. There is no way to
  remove a model price and go back to the provider's rates: set a price equal to
  them.
* A zero or negative rate is refused, a price cannot take effect in the past, and
  a rate that moves by more than 50% is refused until the request confirms it.
* A run is charged the price in force when it started, a call without a run the
  price in force when it is settled. Late usage is charged the rates its debit
  recorded.
* `cached_input_credits_per_1k` prices the input tokens a provider served from
  its cache; without it they cost the input rate. **Only relay calls are charged
  at it today**: the relay reads `usage.prompt_tokens_details.cached_tokens` (or
  `prompt_cache_hit_tokens`) from the upstream. The model client behind chat and
  automation runs reports no cached count, so their cached input is charged as
  input tokens.
* `cost` records what the model costs the platform in a named currency, for
  margin reports. It is never charged.

The AI relay prices each call by the upstream model the requested name runs on:
the one the `relay` setting's `model_map` names, else the relay provider's
catalogue model of that name, else that provider's default model.

## Settling

* A chat or triggered run is settled once, when it reaches a terminal state
  (completed, failed, cancelled, interrupted): the tokens actually used are
  billed even when the run failed. The ledger row is a `DEBIT`; a unique index
  on `(run_id, entry_kind)` for debits makes a retried settle find it instead of
  charging twice. Usage that arrives after the debit (a cancel that raced an
  in-flight call) is billed as a small `ADJUST` row that carries the same rates,
  so a run's total is always the price of all its tokens (`credits_charged` on
  the run).
* A recovery sweep (the first copilot request per workspace after a restart)
  bills finished runs from the last 48 hours that have no debit, which covers a
  crash between a run ending and its settle.
* Calls without a run are billed once under a deterministic key: Copilot
  suggestions (`suggest`), bank-match proposals (`reconcile`), the legacy
  `/copilot/chat` (`copilot_chat`), document field suggestions and AI-assisted
  document extraction (`document`) and live evals (`eval`). The ledger `run_id`
  of such a row holds that key, not a run.
* Billing never fails the work: a billing error is logged as a `metering_error`
  event and the run or call carries on. The admin "test connection" probe is
  not metered.

## Enforcement

With enforcement on (the default), starting a chat run, a retry, a
suggestion, a bank-match proposal or a document suggestion for a **priced**
model or provider is refused when the balance is at or below zero, or below
the minimum reserve. The refusal is HTTP 402, code `INSUFFICIENT_CREDITS`,
message "You are out of AI credits." A triggered run is refused the same way
before its first model call and fails `insufficient_credits`. Unpriced providers
are never refused. Nothing is held back while a run is in flight: a run that
overshoots takes the balance negative and the next one is refused. A billing
database that cannot answer does not block work (fail open, logged).

The enforcement switch, the signup grant and the minimum reserve are the
`credits` platform setting (`PUT /api/v2/admin/settings/credits`), read from the
database when they are needed, so a change needs no restart. A field not set
there takes its environment variable (`AI_CREDITS_ENFORCE`,
`AI_CREDITS_SIGNUP_GRANT`, `AI_CREDITS_MIN_RESERVE`), then its default (on, 100,
0).

## Firm credit pools

An accounting firm can hold a shared balance that its people draw on for client
work (`global_catalog.firm_credit_pools`). A call is client work when the
person's membership of the workspace comes from the firm, and the firm, its
attachment to the workspace and the pool all exist. Anything else, including the
same person in their own workspace, is charged to the person.

* A firm has a pool from the first time an operator funds it or sets its limits
  (`docs/admin/api-contract.md`, "Firm credit pools").
* Who pays is decided when the call is checked and again when it is settled. If
  a person joins or leaves the firm while a run is going, the settle decides.
  Late usage always goes to whoever paid the run's debit.
* The pool is refused like a personal account, under the same switch and
  reserve, and also once the calendar month's use (UTC) reaches `monthly_limit`.
  As everywhere, nothing is held back, so runs in flight can pass the limit.
* AI relay calls name no workspace and are always charged to the person.
* `GET /api/v1/copilot/credits` shows the person's own balance and says
  `paid_by: "firm"` when a pool pays in the workspace they are in.

## Accounts, grants and adjustments

An account is created on first use with a `SIGNUP` ledger row of the signup grant
(default 100). Changing the grant affects accounts created afterwards. A platform administrator grants or
removes credits with `POST /api/v2/admin/users/{id}/credits`
`{"amount":"50.0","memo":"..."}` (signed decimal string, at most six places):
`GRANT` for a positive amount, `ADJUST` for a negative one, audit-logged in the
same transaction. A result outside the representable range is refused.
`GET /api/v2/admin/users/{id}/credits` shows one user's balance and ledger, and
`GET /api/v2/admin/ai-usage?from&to&user_id&model_id&limit` rolls the ledger up
per day, provider and model (runs, tokens, credits) with totals.

A person sees their own balance with `GET /api/v1/copilot/credits`.

## Who is billed

* Chat runs, retries and suggestions: the signed-in person.
* Triggered (automation) runs: the person the automation acts as, which the run
  records as `proposed_by_user_id` (the automation's `run_as_user_id`). There is
  no signed-in person, so this is the principal the owner configured.
* AI-assisted document extraction: the `USER` principal of the command that
  queued the extraction job.
* Live evals, and anything whose person cannot be found: nobody. The row is
  written with the nil user id (all zeros), `priced = false`, memo
  `unattributed`, and no account is touched.

## Ledger fields (`global_catalog.ai_credit_ledger`)

`entry_id`, `user_id`, `tenant_id`, `entry_kind` (`GRANT`, `DEBIT`, `REFUND`,
`ADJUST`, `SIGNUP`), `amount` (signed; a debit is negative), `balance_after`,
`run_id` (the run, or the key of a call without one), `conversation_id`,
`purpose` (`chat`, `trigger`, `suggest`, `reconcile`, `copilot_chat`,
`document`, `eval`), `provider_id` (the admin console's provider code),
`model_id`, `prompt_tokens`, `completion_tokens`, `rate_input`, `rate_output`,
`multiplier` (the rates used), `rate_cached_input` and `cached_prompt_tokens`
(the part of `prompt_tokens` charged at the cached rate), `price_id` (the
`ai_model_prices` row used; null for the provider's rates), `pool_firm_id` (the
firm whose pool paid; null for the person's own account), `priced`, `memo`,
`created_by` (the admin for a grant), `created_at`. The table rejects updates
and deletes.
