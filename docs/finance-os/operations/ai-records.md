# AI records and moderation

Every call to an AI model is recorded: the whole request, the whole answer, who
asked, when, and for what. The owner decided this on 2026-12-25 so that a
business can meet its audit duties. It replaces the earlier rule that the AI
relay stores metering only.

## What is recorded, and where

| Call | Kept in | Sealed with |
|---|---|---|
| Copilot chat and automation turns (the summary fold too), suggestions, bank matches, document reading, live evals | the workspace's own schema, `ai_call_records` | the workspace's key |
| Calls through the hosted AI relay | the catalog, `relay_call_records`, under the account | the account's key |
| Calls of an app on local books | that computer, `ai_call_records` | a key in the app's data folder |

**An app on local books keeps its records on the person's own computer. When it
uses LedgerMind's cloud AI, the call goes through the relay, and the relay keeps
its own record of the request and the answer on LedgerMind's servers.** The books
stay on the computer; what Copilot sends to answer a question does not.

A file sent with a request is recorded by type, size and digest; the file itself
stays where the person put it. Text that only looks like a file is recorded as text.
The operator's "test connection" probe is not
recorded: it sends fixed words of our own.

Not covered: the chat history (`ai_messages`) is stored as before, unencrypted.
Redacting a document does not reach records made before it; they leave with the
retention period.

## Keys

Each workspace, and each account for relayed calls, has a random key of its own
in `global_catalog.ai_record_keys`, sealed with `ADMIN_SECRETS_KEY`. Rotating
that key re-seals these rows at start-up (see "Rotating `ADMIN_SECRETS_KEY`" in
`docs/admin/api-contract.md`); the records are not rewritten.

- **Losing `ADMIN_SECRETS_KEY` loses every record.** Back it up apart from the
  database; a database backup alone cannot open them.
- Deleting one row of `ai_record_keys` makes that workspace's records unreadable
  for good. The same key seals its webhook signing secrets.
- A local installation makes its own key once, in `ai-records-key` in its data
  folder. A copy of the database without that file cannot be read. The desktop app's
  backup includes the file unless the person leaves it out, and says which. Restoring
  without it removes the rows of `ai_record_keys` nothing opens any more, so that new
  calls can be recorded; the old records stay unreadable, the books are whole.

## When a call cannot be recorded

| Situation | What happens |
|---|---|
| `ADMIN_SECRETS_KEY` works (the default everywhere it is set) | every call is recorded; one whose request cannot be written is refused before it is sent |
| The answer cannot be written, after three tries | the answer is withheld and the call fails with `ai_record_unavailable`. A chat answer may already have streamed to the screen; its run still fails |
| The key is set but not usable | calls are refused |
| No key was ever set up | calls go on **unrecorded**, and `GET /health` shows `ai_records` as `down`. Set the `ai_records` setting to `{"mode": "required"}` to refuse them instead |
| An operator chose `when_possible` or `off` | recording is best effort, or stops; health says so |

A model call in new code that does not say who it is made for
(`ai_records::attributed`) is refused while recording is required.

A record that stays `asked` is a call that never finished: the process stopped,
or the person cancelled.

## Retention

`ai_records` in `/api/v2/admin/settings`: `retention_days` (default **365**) and
`min_retention_days` (default **90**), the shortest period a workspace may choose
for itself. Relayed calls follow `retention_days`.

The worker lane `ai.records_purge` runs at most every six hours per workspace and
removes up to 5,000 records at a time. It writes what it removed, and up to when,
to the workspace's event log; the relay's purge writes `ai_records.purge_relay`
to the operators' audit log. Nothing else can delete a record: the table refuses.
A record that an open moderation item names is kept until the item is resolved.

Backups keep what they held: a purged record is gone from the database at once
and from backups when they expire.

## The workspace's own log (`/api/v2/ai-activity`)

Bearer token and `x-tenant-id`, like the other workspace routes. The owner and
external auditors see everybody's records; anybody else sees their own.

| Route | Answers |
|---|---|
| `GET /api/v2/ai-activity?from=&to=&user_id=&purpose=&limit=&cursor=` | `{ "items": Entry[], "next_cursor", "everyone": boolean }`; no text |
| `GET /api/v2/ai-activity/{id}` | Entry plus `"request"` and `"answer"` |
| `GET /api/v2/ai-activity/export?from=&to=&user_id=&cursor=` | up to 500 records with their text, one JSON object a line (`application/x-ndjson`); header `x-next-cursor` when there are more |
| `GET /api/v2/ai-activity/events?limit=&cursor=` | `{ "items": [{ "id", "at", "actor_kind": "person"\|"operator"\|"system", "actor_id", "action", "record_id", "detail" }], "next_cursor" }`; owner and auditors only |
| `GET /api/v2/ai-activity/retention` | `{ "days", "own_days": number\|null, "platform_days", "min_days" }` |
| `PUT /api/v2/ai-activity/retention` `{ "days": number\|null }` | the same; owner only |
| `POST /api/v2/ai-activity/{id}/report` `{ "reason" }` | 201 `{ "report_id" }`: tells the platform's operators |

`Entry = { "id", "at", "user_id": string|null, "purpose": "chat"|"trigger"|"suggest"|"reconcile"|"copilot_chat"|"document"|"eval", "run_id", "conversation_id", "model", "status": "asked"|"answered"|"failed"|"blocked", "request_bytes", "answer_bytes", "prompt_tokens", "completion_tokens", "finished_at" }`.

Event actions: `viewed` (somebody else's record), `exported`, `reported`,
`retention_changed`, `purged`, `operator_opened`. The event is written before any
text is given out. Errors have the operators' shape,
`{"error":{"code","message"}}`; another person's record answers 404.

## What a refused call looks like

| Code | HTTP | Meaning |
|---|---|---|
| `ai_record_unavailable` | 503 | the call could not be recorded |
| `ai_blocked` | 403 | an operator turned AI off for this person |
| `ai_content_blocked` | 403 | a content check stopped the request or the answer |
| `ai_check_unavailable` | 503 | content must be checked and could not be |

A chat or automation run starts and then fails with the code. A blocked answer
is still charged: the provider was paid for it.

## Content checks

Off by default. An owner sets them with `PUT /moderation/settings`
(`docs/admin/api-contract.md`). A check sends the text to the `/moderations`
endpoint of one AI provider row (`provider_code`, default `moderation`), which
must speak OpenAI's shape and return `category_scores`; **turning it on sends
prompts or answers to that provider.** A category counts when it has a threshold
and its score is at or above it.

- `flag`: checked beside the call, which goes on; a match becomes an item in the
  queue. A check that fails is logged and nothing else.
- `block`: checked before the request is sent, or before the answer is shown. A
  match stops it, and so does a check that cannot be made. Blocking answers
  turns off streaming: the text appears in one piece.

A workspace's requests are checked on the person's own last words, not on tool
results or our instructions. A relayed request is the caller's from end to end, so
every message in it is checked, whatever role it claims; a conversation with
something that counts in it is flagged again on each later call. Tool definitions
are recorded and not checked, and nothing inside an attached file is. Text over
1,280,000 characters cannot be checked; a relayed request is always shorter.

## Moderation

Items hold categories, scores and ids, never text. Reading the text takes a
reason and is written to the operators' audit log and to the workspace's own
event log first, so the workspace can see that it was read. Resolving an item
records the decision only. To act: turn off a person's AI
(`PUT /users/{id}/ai-access`), deactivate the person, or suspend the workspace.

An operator with the database and `ADMIN_SECRETS_KEY` can read records without
these routes. That access is not audited here; keep the two apart.
