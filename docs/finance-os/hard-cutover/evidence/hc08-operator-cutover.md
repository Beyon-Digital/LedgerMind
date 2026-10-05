# HC08 — Operator migration, fencing, reconciliation and restore

Lane branch `finance-os-hard-cutover/hc08-migration` onto
`finance-os-hard-cutover/integration`. Implements HANDOFF §7 end to end on
the existing safe-migration kernel: an operator-only, resumable, per-tenant
cutover chain with a DB-level write fence, secrets-free recovery sets,
restore rehearsal, bound approval, serialized activation, and post-activation
probes.

Required checks: `resumable_operator_upgrade`, `financial_parity`,
`old_writer_fence`, `restore_and_activation_rehearsal` — see
"Test coverage" below.

## State machine — persisted, extended, never renamed

`OperationState` gains `Preflighted`, `Quiesced`, `ApprovedForCutover`
(persisted VARCHAR stays self-describing). The §7 vocabulary maps onto the
persisted enum in `transition.rs` under `TRANSITION_SPEC_VERSION = 2`:

```
DISCOVERED=PLANNED → PREFLIGHTED → QUIESCED → EXPANDED →
BACKFILLING → BACKFILLED → VERIFIED → APPROVED_FOR_CUTOVER →
CANONICAL_ACTIVE=ACTIVATED          failures → FAILED (BLOCKED, resume_state kept)
pre-activation terminal → ROLLED_BACK
```

Every transition goes through `operation::transition`'s `FOR UPDATE` row
gate; the spec is explicit and versioned, no casual enum renames.

## Commands (`service.rs`) — all mutation gated

`migration:operate` scope (`MIGRATION_OPERATOR_SCOPE`) is required on every
mutating command: open, backup, rehearse, preflight, quiesce,
external-scan, expand, verify, approve, activate, rollback, resume,
backfill drive. It is never in `OWNER_SCOPES`; agents/tenants cannot reach
it. `migration.status` / `list_operations` stay member-readable.

| command | entry state(s) | effect |
|---|---|---|
| `migration.open` | — | deterministic identity, stamps plan watermark + stream digest |
| `migration.backup` | any pre-activation | `migration_recovery_sets` manifest: per-table presence/row_count/`bit_xor(hashtextextended())` fingerprint/pk columns/sample keys + catalog facts — `db_connection_string_present` bool only, never the DSN |
| `migration.rehearse` | any pre-activation w/ set | copies every manifest table into scratch `migration_rehearsal_{seq}`, re-reads + re-fingerprints + drops in one tx; `rehearsal_count` bounds re-drills |
| `migration.preflight` | PLANNED | 10 gates + dry-run diff → `PASS` / `NEEDS_REVIEW` (admits on `accept_review=true`) / `BLOCKED` (op FAILED) |
| `migration.quiesce` | PREFLIGHTED | fence engage + watermarks + `migration_quiesced_work` checkpoint of QUEUED/LEASED jobs |
| `migration.external_scan` | QUIESCED..VERIFIED | parked `external_effects` + quarantined `inbox_messages` report; dedupe-keyed `MIGRATION_EXTERNAL_REVIEW` work item |
| `migration.expand` | QUIESCED/EXPANDED | (re-ordered inside the fence window) |
| `migration.backfill` drive | EXPANDED.. | batch chain under tx-local `migration.replay_bypass` |
| `migration.verify` | BACKFILLED/VERIFIED/FAILED | 12 checks — adds `external_effects_held` + `source_domains_untouched` (recovery-manifest fingerprints vs live) |
| `migration.approve` | VERIFIED | consumes P10 approval bound to `approve_intent_digest`; records `migration_approvals` binding |
| `migration.activate` | VERIFIED, APPROVED_FOR_CUTOVER | §7 path re-derives the bound digest from live state — drift ⇒ FAILED/`APPROVAL_STALE`; profile flip + `fence::retire` in the same UoW |
| `migration.rollback` | any pre-activation | cancels pending batches, lifts the fence, ROLLED_BACK |
| `migration.postcheck` | ACTIVATED | 9 probes incl. sandboxed canonical rehearsal write + retired-route negative tests |

## Write fence (`fence.rs` + `tenant.sql` triggers)

`migration_write_fence()` (BEFORE INSERT/UPDATE) on `events`,
`projected_ledger_entries`, `tax_postings`, `chart_of_accounts`,
`book_heads`, `book_journals`, `book_journal_lines`; `migration_job_fence()`
on `jobs` (INSERT non-migration handlers + UPDATE→LEASED blocked under
QUIESCED). The trigger consults `migration_fences` — a process that ignores
a route flag still cannot write. Modes:

- `QUIESCED`: all financial writes denied `migration_write_fenced:*` unless
  the tx set `migration.replay_bypass='on'` (`set_config(...,true)` —
  transaction-local, set at the top of every backfill batch).
- `RETIRED` (set by `migration.activate`, same UoW as the profile flip):
  legacy projection surfaces stay fenced forever; `events` inserts must
  carry `metadata.runtime='canonical'`; ordinary jobs resume.
- `LIFTED`: pre-activation rollback only; writes open again.

## Recovery (`recovery.rs`)

`migration.backup` writes a coherent, secrets-free manifest (32 tables +
catalog facts). `migration.rehearse` proves a restore round-trip — not just
that a dump exists. `verify`'s `source_domains_untouched` check re-
fingerprints the 10 source-domain tables against the latest manifest inside
the window — any escaped write fails parity.

## Approval binding (`approve.rs`, `digest.rs`)

`cutover_intent_digest` binds entity+operation+book+source watermark+stream
digest+parity report id+schema head+build id. `migration.approve` requires
the P10 workflow approval bound to `approve_intent_digest` and records the
cutover binding; `migration.activate` re-derives it from live state — a
changed input invalidates the approval (`APPROVAL_STALE`, op FAILED).

## Test coverage (`tests-container/tests/finance_migration.rs`)

Existing kernel tests re-ordered onto the §7 chain (`open_quiesce_expand`
helper runs backup→preflight→quiesce→expand). New tests:

- `operator_gate_denies_members_but_status_is_readable` — member ctx denied
  on every mutating command; status reads pass.
- `preflight_blocks_on_empty_stream_and_reviews` — BLOCKED on empty stream;
  NEEDS_REVIEW without accept on seeded review/unsupported items.
- `quiesce_fences_every_financial_write_at_db_level` — raw SQL writes to
  events/projected/chart denied; canonical-stamped event denied under
  QUIESCED; foreign job enqueue + claim denied; queued+leased jobs
  checkpointed; migration batch handler + replay bypass admitted.
- `restore_rehearsal_and_rollback_lifts_fence` — manifest secrets-free,
  REHEARSED_PASS, quiesce fence blocks writes, rollback lifts and writes
  open.
- `changed_inputs_invalidate_approval_at_activation` — bypass write after
  approval ⇒ activation FAILED with APPROVAL_STALE.
- `full_cutover_path_postcheck_and_retired_fence` — full §7 sequence to
  ACTIVATED, postcheck all-PASS, RETIRED denies legacy projection +
  non-canonical events, admits canonical events + ordinary jobs.
- `external_scan_reports_parked_effects_and_work_item` — parked provider
  effects durably reported with preserved idempotency keys; dedupe-keyed
  work item (repeat scan mints no duplicate).

Tamper-driven `verify` FAIL proof stands; resume-after-kill proof stands
(existing suite re-run under the new ordering).

## Known gaps / controller notes

- `migration:operate` is enforced as a granted scope, not a role
  capability — `roles.rs` (`authorization/`) is out of lane. If the
  controller wants it as a first-class capability constant, the change is a
  one-line `ALL_CAPABILITIES` add + `required_scopes` arm; the service gate
  already reads `has_scope`, so either works. See
  `evidence/hc08-shared-surfaces.md` for the three required shared-surface
  patches (`authority.rs` operation registry, tenant-template twin sync,
  `schema_diff` extra-table whitelist).
- Production `ledger::commit` writers must run inside a tenant tx whose
  search_path includes the tenant schema — the same routing the UoW
  already enforces. Any future surface writing financial rows outside that
  routing will trip the fence (by design).
- The §18 legacy activation path (VERIFIED + bound activation approval) is
  retained; the §7 path (APPROVED_FOR_CUTOVER + re-derived binding) is the
  preferred production sequence.
