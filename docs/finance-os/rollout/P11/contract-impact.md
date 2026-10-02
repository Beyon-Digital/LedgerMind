# P11 contract impact

Lane `migration-controller`. Normative source: handoff §18 (+ §19.4) and
`contracts/v1/{command-envelope,error-vocabulary,capability-maturity,
lock-order-and-transactions}.md`. This note records every place the
implementation fixed a semantic choice the normative text left open, so
the controller can adjudicate at integration.

## Interpretations that became concrete

1. **The operation ledger is the resume artifact, not a side file.** §18.1.4
   "per-tenant migration ledger/checkpoint" is realized as the
   `migration_operations` row following the P03 `provisioning_operations`
   pattern: `state`/`resume_state`/`completed_steps`/`driver_epoch`/
   `version` + explicit counters (`processed`/`mapped`/`accounted`/
   `unsupported`/`needs_review`) and the `source_cursor` high-water mark.
   Resume = `migration.resume` restoring `resume_state` + bumping
   `driver_epoch` — no separate checkpoint store, no file offsets.

2. **Idempotence is by deterministic mapped ids, layered.** Three layers,
   deliberately different keys:
   - batch **job** dedupe is *epoch-scoped*
     (`migration-backfill:{op}:{epoch}:{seq}`) so a resumed driver gets
     fresh jobs instead of colliding with the dead-lettered ones;
   - batch **command** idempotency is *epoch-free*
     (`migration:{op}:batch:{seq}`) and its `source_refs` cite the
     operation (never the job) so a stale-epoch claimant replays the
     committed receipt — a loud dedupe, not a duplicate posting;
   - **event** identity is `digest::journal_identity(source_event_id)` —
     exactly P07 `bridge.rs`'s deterministic mapping — written into
     `migration_event_map` by PK claim in the same transaction as the
     book projection it explains.

3. **"Unsupported" is a disposition, not a skip.** §18.2's "preserved +
   explicitly classified" is `migration_event_map.disposition`:
   `MAPPED` (journal posted through the book mapping),
   `ACCOUNTED` (chart-of-accounts upserts — recorded lineage, no
   journal), `UNSUPPORTED` (event types the book mapping has no
   semantics for — e.g. `LEGACY_INVOICE_IMPORTED`; the row and its
   digest are preserved and counted), `NEEDS_REVIEW` (header-only or
   otherwise missing original detail — never fabricated). Parity counts
   all four buckets; only MAPPED rows enter the projected totals.

4. **Parity compares decimals as NUMERIC text.** `account_totals_exact`
   does a `FULL OUTER JOIN` of per-account nets computed in Postgres
   (NUMERIC) on both sides, comparing text renderings — no float path
   anywhere, matching the money contract. Lineage checks
   (`mapped_journals_projected`, `no_orphaned_projections`) prove both
   directions: every mapped row lands a journal AND every book journal
   has a map row.

5. **`source_stream_unchanged` is the "existing event bytes/IDs
   unchanged" proof.** `open` stamps `plan_source_digest` (an ordered
   stream digest of retained event ids+bytes); `verify` rehashes the
   live `events` table and compares — the migration never wrote to
   source. This is what makes §25's "existing event bytes/IDs unchanged"
   mechanically provable rather than asserted.

6. **Replay is a principal, not a flag.** §18.2's ReplayContext is a
   resolved execution context bound to a dedicated
   `migration-replay` service principal (`digest::replay_principal_identity
   (entity_id)` → deterministic principal id) whose membership carries an
   EMPTY scope set. `replay::require_replay` fences
   `migration.backfill.batch` to that principal — §18.2(b) (no outbox/
   webhook/mail/payment/AI dispatch) is enforced by zero capabilities,
   §18.2(c) (projection-only permission set) literally by construction,
   not by a code-path flag that could leak.

7. **Activation binds to the operation, not the tenant.** The approval's
   `bound_digest` = `activation_intent_digest(entity_id, operation_id,
   book_id)` over canonical payload `{"operation_id": <uuid>}` — an
   approval for op A never activates op B, and entity-wide vs book-wide
   activation bind different digests. `verify_binding` scope checks
   (`approval.entity_id == ctx.entity_id()`, `book_id` match, observed
   `source_version` match on the `migration_operations` row) run inside
   the activate command's UoW before the flip.

8. **Profile `migration_state` is the capability surface.** §18.1.6's
   "explicit per-tenant migration state/version flip" is
   `legal_entity_profile.migration_state`: `MAPPED → EXPANDED → VERIFIED
   → ACTIVE`. Each transition is a guarded UPDATE inside the same UoW as
   the step that earned it (`EXPANDED` written by expand, `VERIFIED`
   written only on parity PASS, `ACTIVE` written by activate); rollback
   resets to `MAPPED`. New code tolerates non-activated tenants because
   the flip is the only reader-facing change — everything else is
   additive tables.

9. **Rollback is pre-activation-only and restore-shaped.** `migration.
   rollback` admits `{PLANNED..VERIFIED, FAILED}` → `ROLLED_BACK`
   (terminal): it cancels still-queued batch jobs and resets the profile
   capability flag, leaving `migration_event_map`, posted book journals,
   and all retained source rows intact — §18.4's "never delete posted
   rows / truncate a live projection / drop a populated financial table"
   is structural (the command has no DELETE path at all). `ACTIVATED`
   tenants are out of rollback's domain — post-activation unwind is
   forward-repair only (see the runbook).

10. **Error vocabulary is the 17-code set, nothing else.** All lane
    errors map onto `FORBIDDEN` (`operation_state:*`, `profile_state:*`,
    `replay_required`, `batch_seq_stale`, approval-binding denials),
    `RESOURCE_NOT_FOUND`, `IDEMPOTENCY_CONFLICT` (the receipt fence on
    duplicate drives), `VERSION_CONFLICT` (job fencing/lease loss),
    `OUTCOME_UNKNOWN` (driver cannot prove a batch committed — lane
    stops, resume re-derives), `DEPENDENCY_UNAVAILABLE`, `STORAGE_FAULT`
    — `CommandError` passes `code/reason/next_action` through verbatim.

## Deliberate non-choices surfaced for adjudication

- **Batch command payloads embed only `{operation_id, batch_seq}`** — the
  batch bounds (`batch_size`, cursor) are re-read from the op row inside
  the command tx, so a replayed receipt always describes the batch that
  committed, and a job carrying stale bounds can't widen a batch.
- **`driver_epoch` also scopes staleness**: a job whose `input.epoch !=
  op.driver_epoch` is failed `batch_seq_stale`/replays — whichever fires
  first is a tolerated, loud outcome; it never silently writes.
- **NEEDS_REVIEW rows carry `detail` JSONB** naming the missing fields —
  a future work-item lane can claim them via `digest::
  review_work_item_key(source_event_id)` without re-classifying.
- **Migrations other than tenant-scoped ones are out of scope** —
  `global_catalog` is untouched (the replay principal lives in the
  tenant schema via `identity::map_existing_tenant`-style membership).
