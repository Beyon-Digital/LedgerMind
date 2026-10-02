# K02 — Registration: bounded reconciliation candidate/match engine

Worker lane: `reconciliation`. Exclusive resource: `matching-engine`.
Pure in-memory engine — no persistence, no UoW, no REST surface (K03 owns
the commit/session service and consumes `ValidatedMatch::lock_set`).

## 1. Module wiring (controller-owned — please apply at integration)

```rust
// apps/core/src/finance/reconciliation/mod.rs   (new file — controller-owned root)
pub mod engine;
```

```rust
// apps/core/src/finance/mod.rs                  (controller-owned — append)
pub mod reconciliation;
```

After wiring, the public path is
`crate::finance::reconciliation::engine::{generate_candidates, validate_match, ...}`.
The lane's tests (`apps/core/tests/finance_match_math.rs`) compile the module
today via `#[path]`-include — the identical technique used by
`tests/finance_context_values.rs` — so they pass pre- and post-wiring.

## 2. Tenant migrations

**None requested.** The engine is pure: candidate sets are ephemeral values
scoped to a generate→validate call; `TolerancePolicy` is a code-level
versioned object (callers construct it per reconciliation domain, e.g.
`bank.recon` v1 — a persisted policy registry would be K03+/domain-lane
scope and is deliberately not claimed here).

## 3. Domain-lane seams / notes for downstream lanes

- `generate_candidates(left, right, policy) -> Result<CandidateSet, MatchError>`:
  `left`/`right` are domain-agnostic slices. Adapters map bank statement
  lines / book journal lines / open items onto `ReconciliationSubject`
  (sign-normalized residuals — both sides must carry the same signed
  direction; see `SubjectKind` for the kind vocabulary).
- `CandidateSet` is content-addressed (`model_digest`) — callers may compare
  digests across runs instead of diffing candidates.
- `validate_match(&set, &candidate_id, current_left, current_right, policy)`:
  returns `ValidatedMatch { allocations, difference, lock_set }` or a typed
  `MatchError`. `lock_set` rows are `(SubjectRef, expected_version,
  residual_digest)` — K03's transaction takes them as the concurrency guard.
- `MatchError` follows the error-vocabulary layering: domain rejections
  carry a locked code (`RESOURCE_NOT_FOUND`, `VERSION_CONFLICT`,
  `INSUFFICIENT_RESIDUAL`, `UNBALANCED_POSTING`, `FEATURE_UNAVAILABLE`,
  `INVALID_CURRENCY`) + `reason` token + `next_action`; construction-class
  input failures carry `code: None` (below-vocabulary, `ValueError`
  precedent). Unknown candidate ids are `RESOURCE_NOT_FOUND` /
  `unknown_candidate_id` — the engine never falls back.
- N:N is a typed `MatchTruth::Unsupported { rule: ManyToMany }` /
  `FEATURE_UNAVAILABLE` / `nn_match_unsupported` — surfaces as a domain
  truth, never a search.
- `difference` is signed Σ right − Σ left in the member currency. Fee /
  write-off / FX classification of a nonzero difference is K03+ scope —
  the engine only records it exactly.
