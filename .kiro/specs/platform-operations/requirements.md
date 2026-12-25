# Requirements: platform operations

The operator side of the platform: what a platform administrator sets and reads through `/api/v2/admin`. Stage 2 of the programme approved on 2026-12-25. Several sessions own parts of this spec; each part is marked with its owner. A part that is only a heading has not been written yet and must be written by its owner before it is built.

Words: an **operator** is a platform administrator (an admin token with `platform:admin` and an active `platform_admins` row). A **provider** is one row of `global_catalog.ai_providers`. A **model** is one model of a provider, named as the vendor names it. A model is **published** when workspaces may run it, and **retired** when the vendor's model list no longer names it. A **price** is what a model costs in AI credits per 1,000 tokens. **Credits** are an exact decimal (`NUMERIC(20,6)`), never money and never a float.

## Part A. AI model catalogue and pricing (owner: model-prices session)

### 1. Model catalogue

1.1 The system SHALL keep one catalogue row per provider and model id, holding the vendor's model id, a label, the owner the vendor reports, the context window and output limit when known, capability flags, where the row came from (discovery or an operator), when it was first seen, when it was last seen, when it was retired, and whether it is published.
1.2 WHEN an operator refreshes a provider's models THEN the system SHALL read the vendor's model list with the provider's stored key and SHALL add every model not yet in the catalogue as unpublished, SHALL set last-seen on every model the list names, and SHALL clear the retired mark of a retired model the list names again, leaving it unpublished.
1.3 WHEN a refresh returns a complete, non-empty list THEN every unretired model that came from discovery and that the list does not name SHALL be marked retired and SHALL stop being published. A model an operator added by hand SHALL NOT be retired by a refresh.
1.4 IF a refresh's list is cut short or empty THEN the system SHALL retire nothing and SHALL say so in its answer.
1.5 IF retiring a model would leave a provider that needs a model with none published, or the model is the provider's default model, THEN the system SHALL leave that model as it is and SHALL report it as held.
1.6 A refresh, and every other catalogue change, SHALL NOT delete a model row or any of its price rows.
1.7 An operator SHALL be able to add a model by hand, edit a model's label, limits and capability flags, publish a model, hide a model, and restore a retired model.
1.8 The models a provider publishes SHALL be exactly the provider row's `model_ids`, in that order, whichever route changed them, so every process adopts a change the way it adopts any other provider change.
1.9 IF hiding a model would leave a provider that needs a model with none published THEN the system SHALL refuse.
1.10 A retired model SHALL NOT be published until it is restored or the vendor lists it again.
1.11 Every catalogue change SHALL write one audit row in the same transaction. A refresh SHALL be audited with the host and the counts only, never the key.
1.12 An operator SHALL be able to list a provider's models with each model's price in force.

### 2. Per-model prices

2.1 An operator SHALL be able to set a price for a model: credits per 1,000 input tokens, per 1,000 output tokens and, optionally, per 1,000 cached input tokens; an optional provider cost for the same three in a named currency; when it takes effect; and a reason. The system SHALL record who set it.
2.2 Rates and costs SHALL be accepted only as plain decimal strings and stored as exact decimals.
2.3 Prices SHALL be append-only: a change adds a row, and no row is ever changed or removed.
2.4 IF any rate is zero or negative THEN the system SHALL refuse the price.
2.5 IF a price would take effect in the past THEN the system SHALL refuse it.
2.6 IF any rate differs by more than 50% from the same rate of the price in force at the moment the new price takes effect THEN the system SHALL refuse the price unless the request confirms the change, and the refusal SHALL name each such rate with its old and new value. A change of exactly 50% SHALL be accepted without confirmation.
2.7 The price in force for a model at an instant SHALL be the row with the latest effective time that is not after that instant; among rows with the same effective time, the one written last.
2.8 WHEN a model has no price in force THEN it SHALL cost what its provider row's rates and multiplier say, exactly as before this feature.
2.9 An operator SHALL be able to read a model's price in force and its whole price history, each row with the provider cost it was given, so margin can be reported.
2.10 A retired or hidden model SHALL keep its price history.
2.11 Setting a price SHALL write one audit row in the same transaction.

### 3. Metering

3.1 WHEN a run or a call is settled THEN it SHALL be charged with the price in force for its model at the time of the run, or the provider's rates when the model has none.
3.2 The ledger row SHALL record the rates used, the cached-token count charged and the price row used, if any.
3.3 WHEN the provider reports cached input tokens THEN those tokens SHALL be charged at the cached rate; a price with no cached rate SHALL charge them as input tokens.
3.4 Usage that arrives after a run's debit SHALL be charged at the rates the debit recorded.
3.5 The out-of-credits refusal and the minimum reserve SHALL behave as before; a model with a price in force SHALL count as priced.

### 4. What workspaces see

4.1 `GET /api/v1/copilot/models` SHALL list every published model of the provider in use, the default model first and marked, with the fields the answer already has and the same `provider_id`.
4.2 Each listed model SHALL carry its own label, limits, capability flags and price when the catalogue has them, and the provider's otherwise.
4.3 IF a run names a model that is not published THEN the system SHALL refuse it with a reason that says whether the model is hidden, retired or unknown.
4.4 A run on a model with its own limits or capability flags SHALL use them.

### 5. The relay

5.1 Each model name the relay allows SHALL map to one upstream model: the one the relay setting names for it, else the catalogue model of that name, else the relay provider's default model.
5.2 A relay call SHALL be priced with the price in force for its upstream model, or the relay provider's rates.
5.3 IF neither gives a price THEN the relay SHALL refuse the call as unconfigured, as before.
5.4 IF a name maps to a catalogue model that is hidden or retired THEN the relay SHALL refuse the call with a reason that says which.
5.5 IF the relay provider's wire API is not chat completions THEN the relay SHALL refuse the call with a reason that names the wire API.
5.6 The relay's refusals for a missing or deactivated account, a rate or concurrency limit, a model that is not allowed, streaming and an account out of credits SHALL be unchanged.

### 6. Credit settings

6.1 An operator SHALL be able to set the signup grant, the enforcement switch and the minimum reserve as the `credits` platform setting.
6.2 For each of the three, the stored value SHALL win over the environment variable, and the environment variable over the default.
6.3 The grant and the reserve SHALL be accepted only as plain non-negative decimal strings with at most six places.
6.4 A change SHALL be audited and SHALL take effect without a restart.

## Part B. Credit pools and firm credits (owner: another session)

Not written yet.

## Part C. Plans and subscriptions (owner: another session)

Not written yet.

## Part D. AI records and moderation (owner: another session)

Not written yet.

## Part E. Admin roles (owner: another session)

Not written yet.

## Part F. Health (owner: another session)

Not written yet.
