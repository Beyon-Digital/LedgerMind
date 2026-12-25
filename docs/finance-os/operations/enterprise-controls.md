# Enterprise controls

Run by a workspace's owner, in person, under `/api/v2/workspace`. Answers are
`{"ok": true, "data": …}`; errors are `{"error": {"code", "reason", "next_action"}}`.
Spec: `.kiro/specs/enterprise-controls/`. Client: `packages/api-client/src/enterprise.ts`.

## Custom roles

| Route | |
|---|---|
| `GET /roles` | built-in roles, the workspace's own with how many people hold each, and what may be chosen |
| `POST /roles` `{name, description?, capabilities, extra_scopes?}` | 201 |
| `POST /roles/{id}` `{expected_version, role}` | replaces the role for everybody who holds it |
| `POST /roles/{id}/archive` `{expected_version}` | 409 while somebody holds it or an open invitation offers it |

Give one with `custom_role_id` in place of `role`, in
`POST /api/v2/finance/identity/members/{id}/role`,
`POST /api/v2/finance/identity/invite-links` and
`PUT /api/v2/firm/firms/{firm}/clients/{tenant}/assignments/{user}`. A firm's
partners and managers see the ones they may use at
`GET /api/v2/firm/firms/{firm}/clients/{tenant}/roles`.

- `organization:manage` can never be chosen, nor anything the owner does not hold.
- People, roles, keys, exports and webhooks stay the owner's, also when a custom role has `entity:manage`.
- For a firm's people, every capability of the role must be among those of the firm's highest role. A role they hold cannot grow past it, and a lower ceiling moves whoever no longer fits to the ceiling role.
- A custom role does not open other people's AI activity.

## Duty conflicts

`GET /duty-conflicts`, for owners and holders of `audit:read`. It looks at people
and API keys and says what their access allows. A rule that stops people
approving their own request may still prevent it.

## Exports

`POST /exports` with `{"kind": "audit", "from"?, "to"?}` or `{"kind": "workspace"}`;
`GET /exports`; `GET /exports/{id}/files/{name}`. One at a time.

Needs file storage (`MEDIA_STORAGE_BACKEND`) with the same settings on the API
and on `core-worker`. The worker does one step a pass: tables, then documents
about 48 MB at a time, then `manifest.json`. Files are under
`exports/<workspace>/<export>/` and are deleted after 7 days.

Inside: a CSV per table; `access_log.csv` (people, roles
and keys), `members.csv` and `custom_roles.csv`; the documents. Left out, and
named in the manifest: sealed bank account numbers, sealed AI records (export
those from the AI activity log), signing secrets, tokens, and redacted or missing
documents. Text a spreadsheet would run as a formula, or that starts with `'`, has
one `'` added in front, and the manifest says so: take one leading `'` off when
reading the files back, and every value is as stored. Amounts are never changed.

A table that is long goes on in `name-2.csv`. An export that fails five times in
a row ends as `failed`; the log line is `an export step failed`.

## API keys

`GET /api-keys`; `POST /api-keys` `{name, capabilities, expires_in_days?}` answers
201 with `key`, once; `POST /api-keys/{id}/revoke`. Send it as
`Authorization: Bearer lmk_…`; no `x-tenant-id` is needed.

- Works for `/api/v2/finance/commands/*` and `/api/v2/finance/reads/*` only.
- Never: `organization:manage`, `entity:manage`, `policy:manage`, `bill:approve`, `payment:approve`, `payment:release`. Whatever a key holds, it cannot release a payment, mark a return filed, decide an approval or do anything an AI call is never allowed to (`person_required`), nor run an operation that names no capability (`not_open_to_api_keys`).
- A key with `party:write` can change a vendor's bank details, as a person with it can.
- With a reading capability, a key reads what any member can. There is no narrower limit.
- `API_KEY_RATE_PER_MIN` (1 to 6000, default 120) requests a minute for each key, counted by each API process. Past it: 429 `RATE_LIMITED`, with `Retry-After` and `error.retry_after_seconds`. A refused request does not count.
- The audit log shows a key as `SERVICE_PRINCIPAL` with the key's id.

## Webhooks

`GET /webhooks`; `POST /webhooks` `{url, description?, events}` answers 201 with
`secret`, once; `POST /webhooks/{id}` `{expected_version, url?, description?, events?, paused?}`;
`/remove`; `/test`. Log: `GET /webhook-deliveries?webhook_id=&state=dead&limit=&cursor=`,
`GET /webhook-deliveries/{id}`, `POST /webhook-deliveries/{id}/resend`.

Needs `ADMIN_SECRETS_KEY` (the same on the API and the worker) to keep the signing
secret; without it adding is refused, `SECRETS_KEY_UNAVAILABLE`. Addresses must be
https, port 443, on the public internet; this is checked again at every delivery,
and redirects are not followed.

To check a request: take `t` and `v1` from `LedgerMind-Signature`, compute
HMAC-SHA256 of `<t>.<raw body>` with the secret, compare in constant time, and
refuse an old `t`. `LedgerMind-Delivery` is the event's id, the same on every
attempt: ignore one you have seen. Answer any 2xx within 10 seconds.

The worker sends beside its pass: at most five events to one address and 20 for a
workspace at a time, for eight workspaces at once. A slow address delays only its
own events.

After a failure the waits are 1 min, 5 min, 30 min, 2 h, 6 h, 12 h and 24 h; the
eighth failure ends it. Removing an address erases its secret. The log is kept 30
days. An address asks for events as they are when it is saved: if a later version
adds a cause to an event, save the address again.
