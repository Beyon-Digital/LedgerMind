# E07 — Contract impact

## Capability mapping (§8.1 fixed vocabulary)

| Command / read | v1 capability |
|---|---|
| `close.definition.*` (create / revise / activate / retire) | `entity:manage` |
| `close.run.open` | `period:close` |
| `close.readiness.evaluate` | `period:close` |
| `close.evidence.attach` | `period:close` |
| `close.signoff.record` | `period:close` |
| `close.period.commit` | `period:close` |
| `close.period.reopen` | `period:reopen` **+ APPROVED P10 approval binding** |
| reads (`definition_get`, `definitions_list`, `run_get`, `readiness_get`, `period_status`) | `period:close` |

All tokens already exist in `authorization::roles::capability` (P05
vocabulary) — **no new capability names, no scope names, no seed rows**.
`period:close`/`period:reopen` already carry `ledger:write` scope, so a
closer and a poster share the write plane while remaining separately
grantable.

Two authorization invariants beyond the capability gate live inside
the service, not in new vocabulary:

- **Reopen approval binding** — `close.period.reopen` refuses a bare
  `period:reopen` grant: the envelope's `approval_id` must be an
  APPROVED P10 approval bound to the command's payload digest,
  verified and consumed inside the same `uow` transaction (a consumed
  approval cannot arm a second reopen — container-proven).
- **Accountable-owner signoff quorum** — `close.period.commit`
  requires `required_signoffs` distinct principals attesting a stored
  verdict set byte-identical to the live re-evaluation; attestations
  on moved data are `signoffs_stale`, never carried.

## Command surface

Ten new `command_type` strings under the `close.*` prefix
(`finance::close::types::command`); `contract_version` =
`CONTRACT_V1 = 1` — no envelope shape change, no new idempotency
semantics (same `uow::execute` keyed-command pipeline; a replayed
`period.commit` returns the prior receipt and writes nothing).

## Readiness is a versioned set, not a number

`close_readiness_results.source_version` is the contract addition: every
check row stores the JSONB token naming exactly which source
version/snapshot it evaluated (`book_head`, watermarks,
`open_required_items`, per-side maxima, `available` flags). Consumers
diff stored-vs-live tokens — the module itself derives `STALE` at read
time (`effective_results`) and the signoff quorum compares the whole
set byte-for-byte. No readiness percentage exists anywhere.

## No wire-contract changes

No REST/GraphQL routes, resolvers, or payload shapes are added in this
lane — handlers take typed inputs; the controller exposes the command
strings through the standard command surface when the close API lands.
`close_definitions.status`, `close_runs.status`, `verdict`, `kind`,
`level`, and `invalidations.kind` vocabularies are VARCHAR+CHECK
(tenant-local), so the envelope/event contracts stay frozen.

## Cross-module dependencies consumed (read-only)

The lane reads — never writes — these lanes' tables at check time:
`work_items` (P10 OPEN_WORK_ITEMS), `control_findings` ×
`control_definitions` (controls CONTROL_FINDINGS),
`fa_schedule_occurrences` / `rev_recognition_occurrences` (E03/E04
SCHEDULED_POSTINGS), `account_role_mappings` × `book_journal_lines`
(SUSPENSE_REVIEW, AR/AP tie-outs, INTERCO balance),
`recon_*` (K03 BANK_RECONCILED), `temporal_snapshot_manifests` (reopen
invalidation targets), `fiscal_periods`/`books` (P04 — driven through
`context::transition_period`/`reopen_period`, never raw UPDATE).
Every check degrades to `UNAVAILABLE` when its source tables are
unprovisioned — a lane's absence is reported, never green.
