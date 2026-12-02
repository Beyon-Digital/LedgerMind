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
model calls, including the rolling-summary fold it triggered). The rates and
the multiplier are columns of the AI provider row in the admin console
(`input_credits_per_1k`, `output_credits_per_1k` as decimal strings, `credit_multiplier`
in (0, 1000], default `"1"`). A provider is priced when either rate is set. A
provider with no rates costs 0 and its ledger rows carry `priced = false`.
Pricing is per provider row; a provider that lists several models prices them all
the same, so give a model with a different price its own provider row.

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

With `AI_CREDITS_ENFORCE` on (the default), starting a chat run, a retry, a
suggestion, a bank-match proposal or a document suggestion for a **priced**
provider is refused when the balance is at or below zero, or below
`AI_CREDITS_MIN_RESERVE`. The refusal is HTTP 402, code `INSUFFICIENT_CREDITS`,
message "You are out of AI credits." A triggered run is refused the same way
before its first model call and fails `insufficient_credits`. Unpriced providers
are never refused. Nothing is held back while a run is in flight: a run that
overshoots takes the balance negative and the next one is refused. A billing
database that cannot answer does not block work (fail open, logged).

## Accounts, grants and adjustments

An account is created on first use with a `SIGNUP` ledger row of
`AI_CREDITS_SIGNUP_GRANT` (default 100). A platform administrator grants or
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
`multiplier` (the rates in force when it was charged), `priced`, `memo`,
`created_by` (the admin for a grant), `created_at`. The table rejects updates
and deletes.
