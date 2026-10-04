# E02 — Contract impact

## Capability mapping (§8.1 fixed vocabulary)

| Command | v1 capability |
|---|---|
| `books.secondary.create` | `entity:manage` |
| `books.map.create` / `books.map.activate` | `policy:manage` |
| `books.batch.post` | `journal:post` |
| `books.adjustment.post` | `journal:adjust` |
| `books.initialize` | `policy:manage` |

All tokens already exist in `authorization::roles::capability` (P05
vocabulary) — no new capability names, no scope names, no seed rows.

## Command surface

Six new `command_type` strings under the `books.*` prefix
(`finance::books::types::command`); `contract_version` =
`CONTRACT_V1 = 1`, matching the established v1 envelope contract — no
envelope shape change, no new idempotency semantics (same
`uow::execute` keyed-command pipeline; replay binds the recorded
receipt verbatim).

`PostingScope` usage is unchanged: `books.batch.post` carries the full
rule-book list pre-resolved by `batch_scope_books`;
`books.adjustment.post` and `books.initialize` carry the single target
book — `period_guard_for` already FOR SHARE-locks every period row the
scope covers.

## Error vocabulary

No new codes — the lane reuses the fixed §vocabulary via
`finance::books::BooksError`: `FORBIDDEN` (scope/lifecycle/entity
mismatches, no active map, primary-only guards), `NOT_FOUND`,
`PERIOD_CLOSED` (no covering period — `no_covering_period`, or
non-`OPEN` via `ContextError::period_not_open`), `UNBALANCED` (line
shape, residual, zero-source plans), `INVALID_CURRENCY`,
`RATE_REQUIRED` (converted leg with no bound rate — no 1:1 fallback),
`VERSION_CONFLICT`, `RETRYABLE_CONFLICT`, `DEPENDENCY_UNAVAILABLE`,
`APPROVAL_REQUIRED` (pending/rejected initialization approval),
`APPROVAL_STALE` (expired/revoked/consumed/drifted binding), plus
`PAYLOAD_INVALID`/`DUPLICATE_CONFLICT`/… surfaced unchanged through the
`From` impls (`ContextError`, `PostingError`, `WorkflowError`,
`FxError`, `AuthorizationError`, `CommandError`, `PersistenceError`).

## Event vocabulary

One new `events.event_type`: `SECONDARY_BOOK_JOURNAL_ENTRY`
(`finance::books::types::SECONDARY_BOOK_JOURNAL_ENTRY`). It is
**recorded-but-unprojected**: `ledger::command::commit` dispatches
`apply_journal_entry`/`apply_account_upsert` only on the legacy
`BOOK_JOURNAL_ENTRY`/`ACCOUNT_UPSERT` types, so secondary journals land
as truth in `events` (with `execution_id` dedupe) and never touch
`chart_of_accounts.current_balance`, `projected_ledger_entries`, or
`tax_postings` — the legacy read surface stays PRIMARY-only by
construction (no code change in `ledger/`).

New `effect_kind` string vocab: `BOOK_EFFECT_SOURCE`, `BOOK`,
`TREATMENT_MAP`, `BOOK_INITIALIZATION` (VARCHAR column, no CHECK);
`LEDGER_EVENT`/`BOOK_JOURNAL` reused.

## Tables

| Table | Purpose |
|---|---|
| `books` (+2 cols) | `currency VARCHAR(3)`, `policy_version VARCHAR(64)` — nullable; SECONDARY carries the explicit profile, PRIMARY rows backfilled for completeness only. |
| `book_treatment_maps` | Versioned source→book treatment map: unique `(entity_id, source_kind, version)`, one `ACTIVE` per `(entity_id, source_kind)` (partial unique index), `status` lifecycle-guarded. |
| `book_treatment_rules` | Per-map rules: `(book_id, ordinal)` → `MIRROR|REMAP|ADJUST` + `account_map` jsonb. Append-only. |
| `book_effect_sources` | Provenance spine: `journal_id` → book, source (`kind`,`id`), map + version + rule, `rate_version_id`/`rate_id`, `command_id`. Append-only. |
| `book_initializations` | Declared-opening evidence: `book_id` unique → procedure (+version), `source_ref`, `manifest_digest`, `approval_id`, nullable `journal_id`, `command_id`. Append-only. |

Journal truth stays in `book_journals`/`book_journal_lines` (P07) — no
third journal table exists or was added; secondary books reuse the same
schema, keyed by their own `book_id`.

## GraphQL / REST contract

No schema or endpoint change in this lane. The acceptance "a legacy
v1/GraphQL request still returns PRIMARY results only" is met by
construction — no query changes were needed anywhere.
