# P10 contract impact

Lane `workflow` / `workflow-kernel`. Normative source: handoff §8/§16/§17 +
`contracts/v1/{approval-binding,command-envelope,error-vocabulary,capability-maturity}.md`.
This note records every place the implementation fixed a semantic choice
the normative text left open, so the controller can adjudicate at
integration.

## Interpretations that became concrete

1. **The bound material = `payload_digest` with `approval_id=None`.** The
   contract says the approval binds "the exact command" without pinning
   which digest. Implemented: `service::intent_digest` computes the
   canonical `PayloadView` digest over
   `(command_type, contract_version, entity_id, book_id, target,
   source_refs, policy_revision, payload)` with `approval_id` normalized
   to `None`. The SAME material is bound by the approval request AND the
   preview — an approval for one command's digest never binds another's;
   the consuming command's own envelope digest (which covers
   `approval_id`) is the separate receipt digest. A lane-supplied
   `intent` json declares `entity_id`/`book_id` which must equal the
   resolved ctx (mismatch → `intent_entity_mismatch`/`intent_book_mismatch`
   FORBIDDEN).

2. **Stale-vs-forbidden split.** §16 "fail closed" covers two cases with
   different receipts:
   - *Wrong binding* (bound_digest, book/entity scope, preview
     principal/membership, preview digest) → handler `Err(FORBIDDEN)` —
     the UoW rolls back; the denial audit row is written by the kernel.
   - *Moved world* (expired, consumed, revoked, authorization_version,
     policy_revision, expected_version/beneficiary drift, preview
     STALE/EXECUTED/EXPIRED states) → `WorkflowError` at
     `APPROVAL_STALE`/`APPROVAL_REQUIRED` → the executor records a
     terminal DENIED receipt (`uow::recorded`) so the in-tx
     EXPIRED/STALE mark and the denied receipt commit atomically —
     §16's "expiry is lazy but consistent".

3. **Approve/reject are eligibility-gated steps, not votes.** A step
   checks `approver_spec` —
   `{kind:"memberships",membership_ids[]}` |
   `{kind:"capability",capability:"<token>"}` | `{kind:"any_member"}` —
   then SoD (`"sod":"requester_neq_approver"` → requester principal ≠
   decider). `UNIQUE(approval_id, actor_membership_id)` + an explicit
   prior-step read both deny `already_decided`. Terminal rule evaluated
   after each step: any REJECT → REJECTED; `approve_count >= quorum`
   (default 1) → APPROVED. The state UPDATE is guarded
   `state='REQUESTED'` so racing steps can never produce two terminal
   outcomes — the loser re-reads the terminal row and is denied
   `approval_terminal:<STATE>` (FORBIDDEN).

4. **Approval expiry is lazy.** No scheduler: `decide` and
   `verify_binding` mark `REQUESTED → EXPIRED` in-tx when
   `expires_at <= now()`; `workflow.approvals.expire_overdue` sweeps for
   the UI/batch path. Same shape for `action_previews` (`VALID →
   EXPIRED`) — `mark_stale`/`expire` are guarded `status='VALID'` so the
   write is idempotent under retry.

5. **WorkItem dedupe key is source-addressed.** `UNIQUE(entity_id,
   dedupe_key)`. Re-create with the same dedupe key: identical or older
   `source_version` → dedupe return; NEWER `source_version` (or
   `None → Some`) → reopen-in-place on the same row (status OPEN, lease
   cleared, resolution cleared) — §8.3 "source authoritative, attention
   is idempotent". Dead-letter items are keyed `dead-letter:<dl_id>`,
   approval items `approval:<approval_id>`.

6. **WorkItem claim reuses the P08 lease triple exactly**
   (`lease_owner`, `lease_expiry`, `fencing`) — `claim_next` is `FOR
   UPDATE SKIP LOCKED` under §8.3 ordering (`priority DESC, due_at ASC
   NULLS LAST, created_at ASC`); `IN_PROGRESS` items are reclaimable
   only after `lease_expiry <= now()`; transitions from `IN_PROGRESS`
   require (worker, fencing, unexpired lease) and `SUPERSEDED` bypasses
   the fence (source authoritative). `required=true` items cannot be
   DISMISSED.

7. **Dead-letter resolution is source-driven.** `project_delivery`
   validates `event_type='substrate.dead_lettered'` and reads
   `dead_letter_id`/`reason_code`/`safe_detail`/`action_hints` from the
   event payload (the shape P08's `dead_letter_in_tx` writes); the
   delivery is claimed + marked delivered inside the SAME command UoW as
   the WorkItem insert — crash between project and mark cannot double-
   create (dedupe key) or lose intent (the whole command either commits
   or does not). `workflow.dead_letter.resolve` calls
   `jobs::dead::resolve` then bulk-resolves `source =
   dead_letters/<dl_id>` items in the same UoW with
   `resolution_command_id` stamped.

8. **Preview is an evidence-citeable artifact.** `materialize` writes an
   `ACTION_PREVIEW` evidence object (`bucket=workflow`,
   `key=previews/<id>`, checksum = content digest of the plan) plus the
   `policy_decisions` row it cites. The plan column freezes
   `{resolved, intent, policy, intended_effects, evidence_refs,
   validity, extra}` at INSERT — the preview trigger refuses plan
   mutation; `attempt_no` allocates `MAX+1` per dedupe key
   `(entity, membership, command_type, bound_digest, auth_version)` so
   re-materializing after a stale preview gets a fresh row rather than
   resurrecting the stale one.

9. **Deterministic id scheme** — same convention as P09:
   `sha256("ledgermind/finance/workflow/<kind>/v1\0" + length-prefixed
   canonical parts)` → `Uuid::from_bytes(first 16)`. Approval identity
   binds `(entity, operation, bound_digest, request_nonce)`; decision
   identity binds the canonical evaluation input hash; step identity
   binds `(approval_id, actor_membership_id)`; WorkItem identity binds
   `(entity, dedupe_key)`; preview identity binds the dedupe key +
   `attempt_no`.

10. **Error vocabulary is the 17-code set, nothing else.** All lane
    errors map onto `FORBIDDEN`, `RESOURCE_NOT_FOUND`,
    `IDEMPOTENCY_CONFLICT`, `VERSION_CONFLICT` (incl. `lease_lost:*`),
    `APPROVAL_REQUIRED`, `APPROVAL_STALE`, `OUTCOME_UNKNOWN`,
    `RETRYABLE_CONFLICT`, `DEPENDENCY_UNAVAILABLE`,
    `FEATURE_UNAVAILABLE` — `CommandError` passes `code/reason/
    next_action` through verbatim so receipts cite the vocabulary, not
    Rust internals.

## Deliberate non-choices surfaced for adjudication

- **Policy DSL is a small allowlist** (`command_in`, `channel_in`,
  `principal_kind_in`, `capability`, `scope`, `target_kind_in`,
  `book_scoped`, `amount_{gte,gt,lte,lt}` with rule-pinned currency,
  `fact_eq` dot-path). Unrecognized `op` → `Unknown`, which promotes the
  verdict to `REQUIRE_APPROVAL` ("unverifiable input") — never silently
  allows. A lane that needs richer predicates (range sets, `in` on
  facts) extends the allowlist, not the grammar.
- **`workflow.execute` materializes effects from the preview's recorded
  `intended_effects`** — the P11+ posting lanes replace that step with
  their own business writes while keeping the same verify-order
  (preview → policy → approval → write).
