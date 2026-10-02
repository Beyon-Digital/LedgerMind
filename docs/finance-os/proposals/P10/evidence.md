# P10 evidence — policy, shared approval, WorkItem, action-preview engine

Worker lane `workflow` / resource `workflow-kernel` / branch
`devin/p10-workflow` off `finance-os/integration`.

## Gates run (from `apps/core`, `CARGO_INCREMENTAL=0`, one cargo process at a time)

| Command | Result |
|---|---|
| `cargo test` (default suite) | **160 passed / 0 failed / 0 ignored** — unchanged from P09 baseline (the workflow module is not yet wired into `lib.rs`; it compiles only inside the `#[path]`-include shim) |
| `cargo test --manifest-path tests-container/Cargo.toml` | **180 passed / 0 failed / 0 ignored** — every suite incl. `finance_workflow` 11, `schema_diff`, `reads`, `perf_bench`, `db_routing` |
| `cargo clippy --all-targets -- -D warnings` | clean |
| `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | clean |

`finance_workflow` breakdown: policy 1, approval 5
(binds/linearize/sod/expiry/revoke), workitem 3
(claim-competition/lifecycle/dead-letter), preview 2 (fresh
execute/stale-reject). No sleeps anywhere — all concurrency proofs use
the P02 `RaceGate` barrier and deterministic TTL writes (`ttl_secs:
Some(-60)`), never time-travel UPDATEs past the frozen-column guards.

## What the suite proves (all on real Postgres via the P02 harness)

`tests-container/tests/finance_workflow.rs` — 11 `#[tokio::test]`
integration cases. Table contents are asserted through SQL, not mocks.
The module is consumed exactly the way P05/P06 lanes verified their
unwired modules: `#[path]`-include + `core_lib::finance::*` crate-path
shims, so the same code ships untouched once the controller adds
`pub mod workflow;`.

### §8 policy surface

- **Deny-by-default with no active set** — evaluating `default` before
  any set exists records a DENY decision row (the decision is durable
  evidence even for the absence of policy).
- **Deterministic, versioned, explainable**: two evaluations of the same
  `(principal, scopes, target, payload digest)` produce the same
  outcome; the recorded `policy_decisions` row carries
  `policy_set_id`+`revision` (the `policy_revision` token `name@rev` the
  envelope pins), `fired_rules` with rule keys, and `unknowns`.
- **Precedence**: DENY > REQUIRE_APPROVAL > ALLOW, and unknowns on any
  rule above ALLOW escalate to REQUIRE_APPROVAL — a missing `amount`
  fact on an amount-comparison rule records `fact_missing:amount` in
  `unknowns` and escalates rather than granting.
- **Versioned activation**: `upsert` allocates `revision = MAX+1`;
  activating a new revision retires the previous ACTIVE in the same tx;
  `active_set` always reads the single ACTIVE row.
- **Exact-decimal amount rules** compare through `Decimal`, never float;
  a currency mismatch is UNKNOWN (an unverifiable input is never a
  grant), never a cross-currency comparison without an approved basis.

### §16 shared approval

- **Bound digest + scope, fail closed**: `verify_binding` rejects a
  different intent digest (`approval_digest_mismatch`), a different
  entity/book scope (`approval_scope_mismatch`), and an unconsumable
  state — all FORBIDDEN, no committed outcome (rolled back, not even a
  denied receipt: a wrong binding is not an auditable business event of
  this command).
- **Binding is non-consuming**: checks run before the policy gate so a
  mismatched digest surfaces its own reason instead of `policy_denied`;
  `consume_binding` stamps `consumed_command_id` and the `APPROVED_BY`
  evidence edge only after every gate passed, so a denied command never
  burns authority.
- **Approver WorkItem in the same UoW**: `request` creates the
  `approvals`-sourced WorkItem atomically; `decide`/`revoke`/lazy-expiry
  resolve it through `resolve_source_items` in the deciding command's
  tx, stamped with that command id.
- **Concurrent approvers linearize**: `RaceGate`-released competing
  `decide` calls serialize on the row lock — the loser reads the
  terminal state deterministically, no double terminal transition,
  `approval_steps` unique on `(approval_id, actor_membership_id)`.
- **SoD**: `requester_neq_approver` denies a self-approval at
  `check_eligibility` (FORBIDDEN).
- **Expiry is lazy and durable**: a TTL-expired REQUESTED row marks
  `EXPIRED` in-tx and surfaces as a recorded denial (`APPROVAL_STALE` /
  `approval_expired`) — the lifecycle transition commits with the
  receipt.
- **Revoke is terminal + authorized**: only a member holding the
  revoke-capable scope can revoke; post-revoke `verify_binding` →
  `approval_revoked`; single-use is enforced (`consumed_command_id` set
  → second command id → `approval_consumed` STALE denial, approval stays
  APPROVED).

### §16 WorkItem

- **Single-owner claim under competition**: `RaceGate`-released claims
  on one queue — exactly one worker wins (`FOR UPDATE SKIP LOCKED` in a
  CTE + `fencing` bump); the loser claims a different item or nothing,
  never the same lease.
- **Lifecycle fencing**: claimed items transition only under the live
  lease `(worker, fencing)`; wrong fence → `VERSION_CONFLICT`; terminal
  transitions require a non-empty `resolution`; `required` items cannot
  be DISMISSED; terminal rows reject further transitions.
- **Dedupe/reopen**: `(entity, dedupe_key)` dedupes; a newer
  `source_version` on an existing non-terminal key reopens in place
  instead of inserting a second row.
- **Dead-letter → WorkItem**: `sync_dead_letter_work_items` claims the
  `workitems` outbox channel via P08 `outbox::claim`, projects one
  WorkItem per dead-letter event (`source_kind='substrate.dead_letters'`),
  marks deliveries delivered with proof, and `resolve_dead_letter`
  resolves the projected item + calls `jobs::dead::resolve` so the P08
  dead-letter itself leaves the queue in the same UoW.

### §17 action preview

- **Materialize → execute inside the window**: `materialize` records the
  resolved context (principal, membership, `authorization_version`),
  bound digest, policy set/revision + recorded decision id, plan and
  intended effects, and an `ACTION_PREVIEW` evidence object; executing
  with `preview_id` inside its TTL replays the recorded intended effects
  as `command_effects` and marks the preview `EXECUTED` — the plan that
  ran IS the plan that was previewed.
- **Stale fails closed, durably**: each of the five drift checks marks
  the preview STALE (or EXPIRED) in-tx and records a committed DENIED
  receipt carrying the precise reason — `authorization_version_moved`,
  `policy_revision_moved`, `source_version_moved`,
  `beneficiary_moved`, TTL expiry — proven by re-reading the row's
  terminal status after the denial commits.
- **Digest discipline**: `bound_digest` is `payload_digest` over the
  intent with `approval_id` normalized to `None` — identical material
  for approval request, preview, and bound-execution verification, so a
  preview for a different payload or scope never binds.
- **Attempt ordering + reuse**: `attempt_no = MAX+1` per dedupe key;
  re-materializing under the same dedupe key returns the latest VALID
  attempt rather than appending.

## Interop seams exercised

- `uow::execute` for every mutation — approve/decide/revoke/claim/
  transition/sync/materialize/execute all carry `CommandReceipt`s;
  `preview` reads run outside UoW only where marked read-only.
- `uow::recorded(Denied, …)` commits terminal state marks (STALE/
  EXPIRED on previews and approvals) together with the denied receipt.
- P08 jobs substrate: `outbox::claim` on `workitems`,
  `mark_delivered` with proof, `jobs::dead::resolve`, `ClaimSpec`
  bounds.
- P09 evidence: `objects::record` for `APPROVAL`/`ACTION_PREVIEW`
  documents; `links::append` for `APPROVED_BY → CommandReceipt`.
- P05 authorization: `ResolvedExecutionContext` accessors drive every
  check (`has_capability` for SoD/revoke gates,
  `authorization_version` for preview freshness).

## Known gaps (controller-visible, by design)

- `workflow.execute` materializes preview-recorded `intended_effects`;
  domain lanes (bills/payments) own the real plan builders — the engine
  supplies the binding + freshness machinery, they register the plans.
- No `global_catalog` migration needed (tenant-only); tenant_template
  proposal requests allocation **000120**.
