# P09 contract impact

Lane `evidence` / `evidence-kernel`. Normative source: handoff §9 +
`contracts/v1/{command-envelope,authorization-claims,error-vocabulary}.md`.
This note records every place the implementation fixed a semantic choice
the normative text left open, so the controller can adjudicate at
integration.

## Interpretations that became concrete

1. **`COMMAND_EFFECT` addressing.** `command_effects` rows have no uuid —
   `effect_id` exists but is not published in the P06 surface the lane can
   see. Evidence targets an effect as `target_id = command_id` +
   `detail.effect_index = ordinal`. A `CommandEffect` ref without
   `effect_index` is refused (FORBIDDEN) rather than guessed; scope-checks
   run against the parent receipt row. `links_for_target(kind=CommandEffect)`
   accepts an optional `effect_index` filter and scope-checks via
   `COMMAND_RECEIPT`.

2. **JournalEntry/MediaObject scope = tenant-schema existence.** Neither
   legacy table carries `entity_id`/`book_id`, so "in scope" means "the row
   exists in this tenant schema" — the same rule the P06 lane used for
   receipt-adjacent tables. Entity-scoped suppression is therefore only as
   strong as the schema fence; if a later lane adds entity columns to these
   tables, `refs.rs` should tighten without an API change.

3. **No-oracle is enforced symmetrically.** §9 requires fail-closed
   resolution without existence leaks. `refs::assert_target_in_scope`
   returns the identical `RESOURCE_NOT_FOUND` for "row absent" and "row
   present but foreign-entity" — the suite proves this by fabricating a
   cross-entity `command_receipts` row (its `entity_id` has no FK, so a
   foreign pin can be staged) and asserting missing ≡ foreign.

4. **Supersedes is an edge, never a mutation.** §9 "updates create new
   evidence with a supersedes edge" — implemented as: only
   `TargetKind::EvidenceObject` may carry `SUPERSEDES`; self-target refused;
   cycles refused via bounded BFS over `SUPERSEDES`/`DERIVED_FROM`
   (`upstream_reaches`, treated as cyclic when it hits the hop cap); the
   superseded row is never touched.

5. **Version locator grammar.** `ContextRef.version_locator` accepts
   `"latest"` (default when absent), `"v<N>"`, or a version uuid — anything
   else is FORBIDDEN. The citation emitted is `v{version_no}`.

6. **Deterministic id scheme** —
   `sha256("ledgermind/finance/evidence/{kind}/v1\0" + length-prefixed
   parts)` → UUID. Evidence object identity binds
   `(entity_id, checksum_sha256, document_type, book_id-or-null)`;
   `version_id` binds `(evidence_id, checksum, size)`; `link_id` binds
   `(evidence_id, kind, target_kind, target_id, effect_index-or-null)`;
   `run_id` binds `(version_id, parser sig, model sig, status,
   output sig)` where `output sig = sha256(canonical-json of fields /
   confidences / refs / warnings)`. Length-prefixing removes all
   boundary ambiguity.

7. **Dedupe is an answer, not an error.** Re-recording identical content
   (or an identical edge/run) returns the existing row with
   `deduplicated: true` — matching §9's "dedupe on identical content per
   scope" — while two *concurrent* identical inserts linearize on the
   identity UNIQUE and the loser surfaces `RETRYABLE_CONFLICT`.

8. **Redaction keeps the row.** §9's audit-trail rule means redact is a
   tombstone (`redacted_at` + `redaction_reason` ≤256 chars), not a
   delete — there is no delete API. `resolver` withholds
   `retrieval_handle` for redacted objects (the citation/facts still
   resolve; the bytes-pointer does not). `deletion_eligibility` answers
   policy (`legal_hold`, `retention_class:X`, `linked_edges`,
   `transient_unlinked`) rather than performing deletion.

9. **Extraction review is single-shot and field-complete.** `CORRECTED`
   *requires* `corrected_fields`; `CONFIRMED`/`REJECTED` *forbid* them —
   under-specification in either direction is FORBIDDEN. Model name/
   version travel as a pair (`model_pair_incomplete` if only one is set).

10. **Optimistic concurrency order.** `expected_version` is checked
    *before* state checks (legal_hold / already_redacted) — a stale
    version always reports `VERSION_CONFLICT`, matching the repo-wide
    "failure path must not advance the version" invariant.

## Vocabulary — no new codes

All error paths map onto `finance::context::error` consts exactly:

- absent/out-of-scope anything → `RESOURCE_NOT_FOUND`
- validation, state-transition, cycle/self edges, pair-completeness,
  malformed locator/cursor grammar → `FORBIDDEN` (reason strings are
  domain-specific, codes are not)
- stale `expected_version` → `VERSION_CONFLICT`
- storage hiccups, unique-violation races, malformed keyset cursors,
  retry hints → `RETRYABLE_CONFLICT`

`EvidenceError` converts into `CommandError` losslessly (code/reason/
next_action preserved), so UoW receipts record the same §5 tokens.

## Open question for the controller

Envelope `payload` echoes are compact `json!` projections (not
`Deserialize`-driven round-trips) because `tests-container` has no
`serde` dep — see registration.md §1. If the contract wants the full
request byte-echo in `payload_digest`, the shape is a one-place change in
each `service::*` echo block; the semantics (deterministic digest over
identity-relevant fields) already hold.
