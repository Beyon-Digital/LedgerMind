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

## Part B. The operator platform (owner: model-prices session)

The routes the operator console waits for. `docs/admin/api-contract.md` is the contract.

Words: a **role** is what an operator may do: viewer, support, operator or owner, each including the one before it. A **pool** is one accounting firm's shared balance of credits. A **personal account** is one person's own balance. **Client work** is a call a person makes in a workspace where their membership comes from a firm. An **entitlement** is a named thing an account may use, either a flag or a limit.

### 7. What this core can do

7.1 `GET /me` SHALL give the caller's role and the list of capabilities whose routes exist in this core.
7.2 A capability SHALL be listed only when all of its routes exist.

### 8. Operator roles

8.1 Every active operator SHALL hold exactly one role. Operators that existed before roles SHALL be owners.
8.2 A viewer SHALL be able to read. Support SHALL also be able to activate, deactivate and sign out a person. An operator SHALL also be able to make every other change except those in 8.3.
8.3 Only an owner SHALL be able to manage operators, change platform settings, and create, change, delete or choose the default AI provider.
8.4 IF an operator's role does not allow a change THEN the system SHALL refuse it with 403 and a sentence that says which role is needed, and SHALL change nothing.
8.5 A change route that no rule names SHALL be allowed to owners only.
8.6 Every operator SHALL be able to revoke their own session.
8.7 An owner SHALL be able to list operators, add one, change one's role and revoke one, each with a reason.
8.8 The last active owner SHALL NOT be revoked or given a lower role, also when two such requests arrive together. An operator SHALL NOT revoke themselves.
8.9 The first owner SHALL be created by a documented step outside the API.

### 9. Safer changes

9.1 WHEN a credit adjustment names an idempotency key that was already used THEN the system SHALL answer the first result and change nothing if the account and amount are the same, and SHALL refuse with 409 otherwise.
9.2 Changes to AI providers, settings, plans, prices and a workspace's subscription SHALL accept a reason and record it in the audit row.
9.3 The settings answer SHALL say whether the master key for stored secrets is set and usable, and for each setting whether the environment supplies it. It SHALL NOT give any value from the environment.

### 10. A person's sessions

10.1 WHEN a verified token that names a session is accepted THEN the system SHALL record the session, its person, the client that asked for it when the token says so, and when it was first and last seen, without slowing the request or refusing it when the record cannot be written.
10.2 An operator SHALL be able to list a person's sessions, and to revoke one or all of them with a reason.
10.3 A revoked session's tokens SHALL be refused by every route that accepts a bearer token, for longer than any access token lives.
10.4 A session id SHALL NOT appear in an audit row or a log.

### 11. Health

11.1 `GET /health` under the operator API SHALL answer 200 with the state of each part: catalog database, workspace databases, worker, job queue, AI provider, secrets key and billing service.
11.2 A part that cannot be checked in time SHALL be reported as unknown or down without delaying or failing the others.
11.3 The answer SHALL NOT hold a secret, an address or a workspace's data.

### 12. Firm credit pools

12.1 WHEN a call is client work of a firm that has a pool THEN it SHALL be charged to that firm's pool, and any other call SHALL be charged to the person's own account.
12.2 Every charge SHALL record the person and, when there is one, the workspace, whichever account pays.
12.3 A firm SHALL have a pool from the first time an operator funds it or sets its limits. Until then its people's client work SHALL be charged as before.
12.4 WHILE a pool pays THEN a call SHALL be refused as out of credits when the pool is at or below zero, below the minimum reserve, or has used its monthly limit, under the same enforcement switch as a personal account.
12.5 Usage that arrives after a run's debit SHALL be charged to the account that paid the debit.
12.6 An operator SHALL be able to list pools, read one with its recent entries, read its use this month per client, add or remove credits with a reason and an idempotency key, and set its monthly limit and low-balance mark.
12.7 A pool's balance SHALL equal the sum of its ledger rows, and no pool row SHALL change a personal balance.

### 13. Entitlements

13.1 The system SHALL publish every entitlement it understands, with a label, a description and whether it is a flag or a limit.
13.2 An operator SHALL be able to read and replace what a plan carries: entitlement flags, included monthly credits, seats and client workspaces.
13.3 IF a plan names an entitlement the system does not understand, or a value of the wrong kind, THEN the system SHALL refuse and name it.
13.4 An operator SHALL be able to read what an account really has, and where each entitlement comes from.
13.5 The core SHALL hold no price for an entitlement and SHALL name no payment provider.

## Part C. AI records and moderation (owner: AI records session)

The owner decided on 2026-12-25 that every AI prompt and answer is stored, so that a business can meet its audit duties. This replaces the earlier rule that the relay stores metering only.

Words: a **record** is one call to a model: what was asked, what came back, who asked, and when. A **relayed call** is one a LedgerMind app on somebody's own computer makes through the hosted AI relay. The **workspace log** is the list of a workspace's records.

### 14. Recording

14.1 WHEN a model is called for a workspace THEN the system SHALL store the whole request as text and, once it arrives, the whole answer, encrypted, in that workspace's own storage.
14.2 WHEN the relay forwards a call THEN the system SHALL store the request and the answer, encrypted, under the account that made it. A relayed call names no workspace.
14.3 A file sent with a request SHALL be recorded by its type, size and digest, not by its contents. A file is what a message carries in the place of one and is encoded as one; text that only looks like a file SHALL be recorded as it was sent.
14.4 Each workspace and each account SHALL have its own encryption key, itself encrypted with the platform's master key. A record moved to another workspace, or changed, SHALL NOT open.
14.5 WHILE recording is required THEN a call whose request cannot be recorded SHALL be refused before it is sent, and an answer that cannot be recorded SHALL be withheld and the call reported as failed.
14.6 Recording SHALL be required unless an operator has chosen otherwise, or no master key was ever set up. IF a master key is set but cannot be used THEN calls SHALL be refused.
14.7 WHEN recording is not taking place THEN the operator's health page SHALL say so and why.
14.8 A model call that no code has attributed to a person or a workspace SHALL be refused while recording is required.
14.9 A record's request SHALL never change, its answer SHALL be written once, and a record SHALL be removed only by the purge.
14.10 An app working on local books SHALL keep its records on that computer. The same call, when it goes through the relay, SHALL also be recorded by the relay, and the relay's documentation SHALL say so.

### 15. Retention

15.1 Records SHALL be kept for the workspace's own period when it has set one, else for the platform's period. The platform's default SHALL be 365 days.
15.2 A workspace SHALL NOT set a period shorter than the platform's minimum, 90 days by default.
15.3 The worker SHALL remove records older than their period, and SHALL write down how many it removed and up to when.
15.4 A record that an open moderation item names SHALL be kept until the item is resolved.

### 16. The workspace log

16.1 A workspace's owner and external auditors SHALL be able to list its records, read one, and export them for a period. Anybody else SHALL see only their own records.
16.2 Nobody SHALL be able to read a record of a workspace they do not belong to through these routes.
16.3 WHEN someone reads another person's record, or exports records, THEN the system SHALL write that down before giving out any text.
16.4 An owner SHALL be able to set the workspace's retention period.
16.5 An owner or auditor SHALL be able to see who read, exported and purged records, platform operators included.
16.6 A person SHALL be able to report an answer to the platform's operators, with a reason.

### 17. Content checks

17.1 An operator SHALL be able to set, for requests and for answers separately, whether content is not checked, flagged or blocked, and the score from 0 to 1 at which each category counts. The settings SHALL be replaced whole, with a reason.
17.2 WHEN a check finds a category at or above its score THEN the system SHALL put an item in the operators' queue. It SHALL hold the categories and scores and SHALL NOT hold any text.
17.3 WHILE requests are blocked THEN a flagged request SHALL NOT be sent to the model. WHILE answers are blocked THEN a flagged answer SHALL NOT be shown, and no answer SHALL be shown before it was checked.
17.4 IF content cannot be checked WHILE it is being blocked THEN the call SHALL be refused. WHILE it is only flagged THEN the call SHALL go on.
17.5 A check of a workspace's request SHALL read the person's own last words. A check of a relayed request SHALL read every text of every message in it, whatever role each message claims.

### 18. Moderation

18.1 An operator SHALL be able to list items, read one, and add notes to it, without seeing any text.
18.2 The flagged text SHALL be given only on request with a reason, and that SHALL be written to the operators' audit log and to the workspace's own log before the text is returned.
18.3 An operator SHALL be able to resolve an item once, as dismissed or actioned, with a reason.
18.4 An operator SHALL be able to stop a person using AI, and to allow it again, with a reason. WHILE stopped THEN every model call for that person SHALL be refused.
18.5 Suspending a workspace and deactivating a person stay the existing actions; resolving an item SHALL NOT do either by itself.
