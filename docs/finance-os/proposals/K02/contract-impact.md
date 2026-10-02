# K02 — Contract impact

Worker lane: `reconciliation` (`matching-engine`).

## Locked vocabulary usage (contracts/v1/error-vocabulary.md)

`MatchError` consumes six existing codes — **no new codes introduced**:

| Engine rejection | code | reason token |
|---|---|---|
| Candidate id not in the model | `RESOURCE_NOT_FOUND` | `unknown_candidate_id` |
| Allocated subject absent at validation | `RESOURCE_NOT_FOUND` | `subject_missing:{ref}` |
| Subject version moved | `VERSION_CONFLICT` | `subject_version_moved:{ref}:{exp}->{act}` |
| Policy identity ≠ candidate binding | `VERSION_CONFLICT` | `policy_version_mismatch` |
| Residual no longer covers allocation | `INSUFFICIENT_RESIDUAL` | `residual_exceeded:{ref}` |
| Allocation set fails conservation | `UNBALANCED_POSTING` | `difference_mismatch:{recomputed}!={recorded}` |
| N:N rule requested | `FEATURE_UNAVAILABLE` | `nn_match_unsupported` |
| Multi-currency candidate | `INVALID_CURRENCY` | `currency_mismatch` |
| Construction-class input (subject/policy/ref shape) | `None` | `*_invalid` / `duplicate_subject:*` / `decimal_overflow` |

No contract files touched. No wire schema added — the engine is invoked
in-process; serialization of `CandidateSet`/`ValidatedMatch` is deferred
to the lane that exposes reconciliation over the API perimeter (K03+).
`Money`/`AccountingDate`/`CurrencyCode` usage follows
`precision-and-rounding.md` (Decimal scale ≤ 4, |v| < 1e24, checked
arithmetic, no floats anywhere).
