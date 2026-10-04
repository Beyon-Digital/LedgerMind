# E03 — Contract impact

## Capability mapping (§8.1 fixed vocabulary)

| Command | v1 capability |
|---|---|
| `assets.asset.register` / `assets.deferral.register` / `assets.lease.register` | `entity:manage` |
| `assets.asset.capitalize` / `assets.occurrence.post` / `assets.occurrence.post_due` | `journal:post` |
| `assets.schedule.revise` / `assets.asset.impair` / `assets.asset.dispose` / `assets.deferral.settle` | `journal:adjust` |
| `assets.lease.profile.create` / `assets.lease.profile.enable` / `assets.lease.activate` | `policy:manage` |

All tokens already exist in `authorization::roles::capability` (P05
vocabulary) — no new capability names, no scope names, no seed rows.

## Command surface

Thirteen new `command_type` strings under the `assets.*` prefix
(`finance::assets::types::command`); `contract_version` =
`CONTRACT_V1 = 1`, matching the established v1 envelope contract — no
envelope shape change, no new idempotency semantics (same
`uow::execute` keyed-command pipeline; replay binds the recorded
receipt verbatim).

Approval binding follows the P10 contract: revise / impair / dispose /
settle / profile-enable bind `approval_id` through the envelope
`PayloadView` (the approval's `bound_digest` equals
`envelope.payload_digest()`), `verify_binding` runs non-consuming
BEFORE the gates and `consume_binding` runs LAST inside the UoW — a
consumed approval can never be replayed (`APPROVAL_STALE`).

`PostingScope` usage is unchanged: posting commands carry the
accounting date + the map-resolved book list (pre-read by
`scope_books_for_source_kind` / `occurrence_scope` to size the
envelope; re-resolved authoritatively inside the UoW);
`period_guard_for` already FOR SHARE-locks every period row covered.
`occurrence.post_due` on a non-`ACTIVE` schedule returns an honest
`{posted: 0}` success so periodic sweeps are safe no-ops.

## Posting families (E02 `source_kind` vocabulary)

`FA_ASSET_ACQUISITION`, `FA_DEPRECIATION`, `FA_PREPAID`, `FA_ACCRUAL`,
`FA_IMPAIRMENT`, `FA_DISPOSAL`, `FA_SETTLEMENT`, `FA_LEASE`
(`finance::assets::types::source_kind`). Every family requires an
ACTIVE `book_treatment_maps` row to post — no map, no journal
(`FORBIDDEN no_active_treatment_map`). `ADJUST` rules report
`feature_unavailable(book_adjust_unsupported)`; nothing is silently
approximated.

## Error vocabulary

No new codes — the lane reuses the fixed §vocabulary via
`finance::assets::AssetsError`: `FORBIDDEN` (capability miss,
cross-scope resource, no active map, lifecycle edge),
`RESOURCE_NOT_FOUND`, `PERIOD_CLOSED`, `UNBALANCED_POSTING`,
`INVALID_CURRENCY`, `RATE_REQUIRED`, `VERSION_CONFLICT`,
`RETRYABLE_CONFLICT`, `DEPENDENCY_UNAVAILABLE`, `APPROVAL_REQUIRED`,
`APPROVAL_STALE`, `FEATURE_UNAVAILABLE` (unreviewed lease profile,
unimplemented adapter, unbounded depreciation method — the lane reports
unavailability rather than claiming a standard it does not implement),
`PAYLOAD_INVALID`, plus `From` pass-throughs for `ContextError`,
`PostingError`, `WorkflowError`, `FxError`, `AuthorizationError`,
`CommandError`, `PersistenceError`.

## Event vocabulary

No new `events.event_type` — journals commit through E02's leg
primitives (`BOOK_JOURNAL_ENTRY` primary / `SECONDARY_BOOK_JOURNAL_ENTRY`
secondary), so legacy projections stay untouched by construction.
Domain provenance lands in the append-only `fa_events` subject log and
typed `fa_journal_links` edges
(`ACQUISITION|CHARGE|IMPAIRMENT|DISPOSAL|SETTLEMENT|REVERSAL|LEASE`).

New `effect_kind` string vocab (`VARCHAR`, no CHECK): `FA_ASSET`,
`FA_DEFERRAL`, `FA_LEASE`, `FA_LEASE_PROFILE`, `FA_SCHEDULE`,
`FA_SCHEDULE_VERSION`, `FA_OCCURRENCE`, `FA_JOURNAL_LINK` — published
per command as business ids + effect rows; `LEDGER_EVENT`,
`BOOK_JOURNAL`, `BOOK_EFFECT_SOURCE` reused unchanged.

## Lease profiles — bounded by construction

`fa_lease_profiles` ships DISABLED; activation is a bound
`assets.lease.profile.enable` (approval + review binding recorded on
the row), and an enabled profile still reports `FEATURE_UNAVAILABLE`
when its adapter is unimplemented. No profile claims generic coverage
of any lease standard — the module stores contract/cashflow facts and
refuses everything else.
