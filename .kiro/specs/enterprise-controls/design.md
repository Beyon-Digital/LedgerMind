# Design: enterprise controls

Code: `apps/core/src/enterprise/`. Routes: `/api/v2/workspace/*`, all through
`wire::resolve`, owner only unless said otherwise. None of it is a finance
command or in the action catalogue, and none is ever offered to a model.

## Where access is decided

`entity_memberships.role` stays an enum. A custom role is a row of
`workspace_roles`; a member who holds it has `custom_role_id` set and `role` =
`DATA_ENTRY`, which a CHECK enforces, so code that reads only `role` sees the
least a writer can hold, narrowed by the scopes the role needs. An API key is a
`service_principals` row with a membership and an `api_keys` row of the same id.

`resolve_context` reads all three in its one membership query:

| Found | Role in the context | Capabilities |
|---|---|---|
| neither | the enum | `roles::capabilities_for`, unchanged |
| `custom_role_id` | `CUSTOM` | the role's list; none when the role is not active |
| an `api_keys` row | `API_KEY` | the key's list, less what no key may hold |

Every list is narrowed by the membership's scopes, as today. The approver count
in `finance/workflow/approval.rs` computed capabilities from the enum; it now
uses the same function.

A role's scopes follow from its capabilities (`roles::scopes_for`). Tax work and
Copilot have scopes and no capability, so a role may add `tax:read`, `tax:write`
and `copilot:write` by name.

Tests build the catalogue from `authorization::ddl::CATALOG_DDL`, so the access
tables are in that constant and, word for word, in migration 000038. A unit test
compares the two.

### Alternatives set aside

- A `CUSTOM` enum value: `ALTER TYPE ... ADD VALUE` cannot run in a transaction on the oldest Postgres we support.
- Checking a firm's ceiling on every request: it is checked in the transactions that can break it, under a lock on the role.

## Data

| Migration | What |
|---|---|
| catalog 000038 | `workspace_roles`, `entity_memberships.custom_role_id`, `api_keys` |
| catalog 000039 | `workspace_invite_links.custom_role_id`; new `membership_audit` actions |
| tenant 000453 | `workspace_exports` |
| tenant 000454 | `webhook_endpoints`, `webhook_deliveries`, `webhook_attempts`, the trigger that queues |

Owner actions on people, roles and keys go to `membership_audit`; on exports and
webhooks to `command_audit_events`. The audit export holds both.

## Exports

One at a time per workspace. The lane `workspace.exports` does one step per pass:
all tables in one `REPEATABLE READ, READ ONLY` transaction, then documents about
48 MiB at a time, then a manifest. Each step holds a lease with a token; a step
whose lease was lost cannot finish, and file names are fixed, so a repeated step
writes the same files. Five failures in a row end the export as failed.

Tables are CSV with every value as Postgres prints it, so amounts stay exact. Text
that a spreadsheet would run as a formula, or that starts with `'`, has one `'`
added in front: taking one leading `'` off gives every value back.
Tables are found from the schema, so a new table is exported without being
listed. Binary columns and the columns and tables in `exports::SECRET_*` are left
out; the manifest names them. Files are ZIP without compression, written by
`enterprise/zip.rs`: the `zip` crate is only in the OCR build, and adding it
changes three lock files.

## API keys

`lmk_` and 32 random bytes. `wire::resolve` refuses keys; `wire::resolve_caller`
accepts them and is used by commands and reads only, so a new route is closed to
keys until somebody opens it. A key may run an operation only if
`api_keys::refused(operation)` is `None`: not a floor operation, not in
`act_gate::excluded_reason`, not a decision or approval, and with a capability
named in the authority table. The floor is checked again in
`authority::authorize`. Reads need `ledger:read`, which a key has when it holds a
reading capability; it can then read what any member can. Each key has
`API_KEY_RATE_PER_MIN` requests a minute (120); past it the answer is 429
`RATE_LIMITED` with `Retry-After` and `retry_after_seconds`.

## Webhooks

An `AFTER UPDATE` trigger on `command_receipts` queues a delivery per active
address that asked for the operation. It is a trigger, not a statement in
`uow::execute`, because the unit of work also runs on schemas without these
tables. The body is made from the receipt when it is sent:

```json
{ "id": "…", "event": "journal.posted", "occurred_at": "…", "workspace_id": "…",
  "entity_id": "…", "operation": "journal.post", "resources": [{ "kind": "…", "id": "…" }] }
```

`LedgerMind-Signature: t=<unix>,v1=<hex>` where `v1` is HMAC-SHA256 of
`<unix>.<body>`. `LedgerMind-Delivery` is the `id`, the same on every attempt:
delivery is at least once. Waits after a failure: 1 min, 5 min, 30 min, 2 h, 6 h,
12 h, 24 h. Any 2xx counts as received; redirects are not followed.

Sending happens beside the pass (`webhooks::Courier`): one batch of a workspace
at a time, eight workspaces at once, 20 events a batch and at most five of them
to one address, 10 seconds an attempt. A workspace that finds every place taken
waits for a later pass, which starts at another workspace.

The secret is sealed with the workspace's data key (`ai_records::keys`), so it
follows the master key's rotation. With no usable master key an address cannot be
added.

## Limits

- The duty report says what access allows. An approval rule that stops people approving their own request may still prevent it.
- A key that can read can read what any member can; there is no per-area read limit.
- A key's rate is counted by each server process, so with three API processes a key can reach three times the rate.
- Some lists outside this feature still show "Data entry" for somebody with a custom role.

## Properties

1. A custom role gives exactly the chosen capabilities whose scopes are held, never one outside the owner's set. (1.2, 1.3)
2. Scopes derived from a set of capabilities are enough for each of them, and `workspace:write` appears only when a chosen capability needs it. (1.1)
3. A custom role is within a firm's ceiling exactly when its capabilities are a subset of the ceiling role's. (1.7)
4. Narrowing a context by token scopes never adds a capability, for built-in and custom roles alike. (1.3)
5. The duty report names exactly the rules whose capabilities are all held. (2.1)
6. No key can be given a refused capability, and every floor or excluded operation is refused to a key. (4.2, 4.3)
7. A ZIP lists back every file with its bytes, and a CSV parses back to the same values once one leading `'` is taken off; no field would run as a formula. (3.2, 3.7)
8. A signature verifies for its own time, body and secret only. (5.3)
9. Waits never shrink, and the eighth failure is the last. (5.4)
10. A key never gets more than its rate in any minute, and the wait it is told is enough. (4.7)
