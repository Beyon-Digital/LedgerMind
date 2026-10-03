# X05 — Contract impact

**None on existing contracts.** X05 adds a new module subtree; it does
not touch any `contracts/v1/` document, the GraphQL SDL, the REST
perimeter, golden fixtures, or the api-client exports.

## Vocabulary used (existing, unchanged)

- Error codes: `FORBIDDEN`, `RESOURCE_NOT_FOUND`, `VERSION_CONFLICT`,
  `IDEMPOTENCY_CONFLICT`, `FEATURE_UNAVAILABLE`,
  `DEPENDENCY_UNAVAILABLE`, `RETRYABLE_CONFLICT` — all from
  `contracts/v1/error-vocabulary.md`. No `VALIDATION_*` codes; manifest
  shape failures surface as `FORBIDDEN` with a `manifest_*:` reason
  (they are trust-boundary violations, not user-fixable field errors).
- Capability tokens: `policy:manage` for all five commands,
  `audit:read` for all reads — existing vocabulary, no new token
  proposed.
- Capability gradation (`calculation` / `return_preparation` /
  `submission_adapter` / `official_submission`) is pack-metadata
  vocabulary internal to `finance::extensions`, not a contract
  amendment.

## New command strings (module-internal; not router edits)

`extensions.packs.register`, `extensions.config.append`,
`extensions.config.review`, `extensions.packs.activate`,
`extensions.packs.suspend` — declared in
`finance::extensions::types::command`, dispatched through
`uow::execute` like every other finance command. Router/service wiring
is a registration request (see `registration.md` §4: none required —
service functions are the surface).

## Money / timestamps

X05 stores no monetary amounts (config row payloads are opaque JSONB
kept decimal-string-safe by spec, never arithmetized). All timestamps in
read views use `to_rfc3339()`. No binary float.

## No worldwide-compliance claims

The registry advertises exactly what is installed, reviewed, activated,
and compatibility-passing — nothing more. Capability queries return an
empty list when no pack is activated; there is no directory-derived
advertisement path.
