# P08 contract impact

Lane `runtime` / `jobs-kernel`. Normative sources: handoff §7
(outbox/inbox, leased jobs, external effects, dead-letters), §7.3 provider
state chain, ADR-0001/0007, `contracts/v1/command-envelope.md`,
`lock-order-and-transactions.md`, `error-vocabulary.md`. This note records
every place the implementation fixed a semantic choice the normative text
left open, so the controller can adjudicate at integration.

## Interpretations that became concrete

1. **Outbox = transport, `command_effects` = ledger.** The prompt pins the
   split: `command_effects` is the durable effect ledger; `outbox_events`
   is the *delivery intent* staged atomically in the same UoW. Delivery
   bookkeeping (state, attempts, lease, proof) lives on the separate
   mutable `outbox_deliveries` — `outbox_events` itself is append-once and
   never mutated, matching §7.1's "immutable event rows."

2. **`event_id` derives from `(entity_id, event_key)`** — same
   deterministic-identity discipline as P06 effect ids, namespaced
   `ledgermind/finance/jobs/outbox/v1`. Restaging identical bytes is a
   no-op dedupe; drift under the same key is `outbox_payload_digest_mismatch`
   (`IDEMPOTENCY_CONFLICT`) — never an overwrite.

3. **One `due_at` clock.** §7 mentions scheduled work and retry backoff as
   separate ideas; both fold into a single `due_at` (earliest claimable
   timestamp) so one partial index (`WHERE state='QUEUED'`,
   `ORDER BY due_at`) bounds every queue scan. Backoff = capped
   exponential (250ms base → 60s cap) + deterministic jitter derived from
   the row id — no RNG, no wall-clock coupling in tests.

4. **`attempts` counts recorded failures, not executions.** A worker crash
   consumes no retry budget: reclaim fires on `lease_expiry` alone.
   `max_attempts` therefore bounds *poison* loops, not crash recovery —
   the handoff's "no infinite retry" reads as bounded recorded attempts
   while crash reclaim stays unbudgeted.

5. **Non-idempotent outcome-ambiguity parks, never re-drives.** §7.3:
   `CLAIMED`/`SUBMITTED` with an expired lease and no safe idempotency is
   moved to `OUTCOME_UNKNOWN` + `reconciliation='PARKED'` + a
   dedupe-stable `dead_letters` row (`outcome_unknown`). Idempotent ops
   instead re-queue under the SAME `provider_idempotency_key` — the
   provider-side dedupe is what makes re-drive safe. Only
   `effects::reconcile` resolves a park (CONFIRMED/FAILED/redrive), and it
   closes the matching dead-letter in the same transaction.

6. **`provider_idempotency_key` is UNIQUE with `connector`** — replaying a
   consumed effect can never re-emit: the key is the provider's own
   idempotency token, derived deterministically from the execution key.
   A staged-but-never-claimed replay is a dedupe hit, not a second emit.

7. **Dead-letters emit `substrate.dead_lettered` on `workitems`.** §7's
   WorkItem requirement ("actionable, safe details, retry/reconcile
   actions") is a *projection* over the durable `dead_letters` table —
   P08 writes the rows + the outbox event that lets P10's lane project
   them; it does not implement WorkItems itself. `safe_detail` +
   `action_hints` are the projection's inputs.

8. **Cancellation is recorded, not proven, post-claim.** §7.2 wording —
   `request_cancel` is terminal only pre-claim (`QUEUED → CANCELLED`,
   never dispatchable); post-claim it sets `cancel_requested` and the
   in-flight owner's fenced finalize still lands authoritatively.

9. **Fairness is a `max_inflight` lease cap per claim spec.** §7.2's
   "per-tenant worker limits" reads as a live-lease count bound per queue
   (a `live_leases` CTE inside the claim tx), not a global semaphore —
   the claim transaction itself enforces the bound atomically.

10. **`tokio::spawn` is never ownership.** The claim tx commits the lease
    row BEFORE any handler/adapter work; `fencing` increments on every
    claim, and every finalize carries `(owner, fencing)` — a zombie owner
    misses with `lease_lost:{kind}:{id}` (`VERSION_CONFLICT`), reported,
    never silently overwritten.

11. **Row-level ops stay `pub` for later lanes.** Entry points stage rows
    inside their own UoW tx (`outbox::stage`, `queue::enqueue`,
    `effects::stage`, `inbox::record`); the one-shot `worker::*_once`
    passes compose claim→work→finalize for pollers. Neither spins a
    background loop — scheduling lives in the local runtime lane, not the
    substrate.
