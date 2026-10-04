# E03 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; nothing else in the
lane touches those files. The module compiles standalone today via the
`#[path]`-include shim inside
`apps/core/tests-container/tests/finance_schedules.rs` — identical bytes
to the post-wiring build (`super::` resolves under `assets`, `crate::`
through the test's shim tree).

## 1. `apps/core/src/finance/mod.rs`

```rust
pub mod assets;
```

(add the line alphabetically; `finance/assets/mod.rs` carries its own
doc-comment.)

## 2. `apps/core/migrations/tenant_template/` — allocate + register

Request: **tenant_template `000144`** (head after C0x's `000143`
`create_finance_controls`). Migration package
`docs/finance-os/proposals/E03/migrations/m20261004_0000ALLOCATE_create_finance_assets.{rs,sql}`
— rename `0000ALLOCATE` → the allocated revision, register the `mod` +
`Box::new(...)` lines after the current `m20261003_000143` entries in
`apps/core/migrations/tenant_template/src/lib.rs`. The `.sql` is
byte-identical to `apps/core/src/finance/assets/migrations/tenant.sql`
(`include_str!`ed as `finance::assets::ddl::TENANT_DDL`) and was applied
verbatim inside the container proofs.

DDL is idempotent (`CREATE TABLE IF NOT EXISTS`, `CREATE UNIQUE INDEX IF
NOT EXISTS`, `CREATE OR REPLACE FUNCTION`, `DROP TRIGGER IF EXISTS` +
`CREATE TRIGGER`); VARCHAR+CHECK vocab — no new enum types, no
`CREATE INDEX CONCURRENTLY`.

Tables (10):

- `fa_assets` — acquisition/source identity, capitalization date,
  location + custodian, useful-life/residual policy, method,
  `row_version` CAS, lifecycle `REGISTERED|CAPITALIZED|DISPOSED`
  (append/guard triggers: no delete, frozen natural key, monotone
  version, legal lifecycle edges only).
- `fa_asset_components` — append-only components of a registered asset
  (`entity_id, asset_id, ordinal` unique; append-only trigger).
- `fa_deferrals` — prepaid/accrual source contracts: document +
  contract refs (`source_kind`/`source_id`), total, allocation basis,
  balance + expense accounts, lifecycle `ACTIVE|COMPLETE|SETTLED`.
- `fa_lease_profiles` — gated policy profiles: `standard`,
  `capabilities` (jsonb), `review` binding, status
  `DISABLED|ACTIVE|RETIRED`. Profiles ship DISABLED; enablement
  requires a bound approval (see §3).
- `fa_leases` — contract/cashflow facts bound to a profile:
  term/payment cadence, payments jsonb, `profile_id` + review binding,
  status `REGISTERED|ACTIVE|TERMINATED`.
- `fa_schedules` — the versioned schedule header: `subject_kind`
  (`ASSET|DEFERRAL|LEASE`) + `subject_id`, `active_version_id`,
  lifecycle `ACTIVE|COMPLETE|TERMINATED`.
- `fa_schedule_versions` — append-only assumption versions:
  `(schedule_id, version)` unique; superseded on revise — never
  rewritten (append-only trigger).
- `fa_schedule_occurrences` — the posting grid: unique
  `(schedule_version_id, book_id, fiscal_period_id, kind)` plus partial
  unique `fa_occurrences_live` over
  `(schedule_id, book_id, fiscal_period_id, kind) WHERE status IN
  ('PENDING','POSTED')` — the `asset+book+period+schedule_version`
  identity that makes a retry a no-op. `kind = CHARGE|REVERSAL`.
- `fa_journal_links` — typed provenance edges:
  `{journal, book, entity, subject, link_kind
  (ACQUISITION|CHARGE|IMPAIRMENT|DISPOSAL|SETTLEMENT|REVERSAL|LEASE),
  occurrence, schedule, amount, reverses_journal_id, command_id}` —
  append-only.
- `fa_events` — per-subject append-only event log
  (`subject_kind+subject_id`, monotone `event_seq`, command lineage).

Guards: `fa_append_only()` (components, versions, links, events);
per-table `*_guard()` (row_version +1 CAS, frozen natural key,
lifecycle-edge legality) + `*_no_delete()` on assets/deferrals/
schedules/occurrences/leases/profiles.

No `global_catalog` migration — all commands reuse existing
capabilities (`entity:manage`, `policy:manage`, `journal:post`,
`journal:adjust`); the controller's `000005` slot stays unused.

## 3. Command dispatch table

| `command_type` | handler (`assets::service`) | capability | posting scope | `CommandTarget` |
|---|---|---|---|---|
| `assets.asset.register` | `register_asset` | `entity:manage` | — | — |
| `assets.asset.capitalize` | `capitalize_asset` | `journal:post` | date + all `FA_ASSET_ACQUISITION` map books | `fa_assets/{asset_id}` |
| `assets.schedule.revise` | `revise_schedule` | `journal:adjust` | — | `fa_schedules/{schedule_id}` + approval binding |
| `assets.occurrence.post` | `post_occurrence` | `journal:post` | date + the occurrence's book | `fa_schedule_occurrences/{occurrence_id}` |
| `assets.occurrence.post_due` | `post_due` | `journal:post` | through-date + the schedule's books (resolved inside the UoW) | `fa_schedules/{schedule_id}` |
| `assets.asset.impair` | `impair_asset` | `journal:adjust` | date + all `FA_IMPAIRMENT` map books | `fa_assets/{asset_id}` + approval binding |
| `assets.asset.dispose` | `dispose_asset` | `journal:adjust` | date + all `FA_DISPOSAL` map books | `fa_assets/{asset_id}` + approval binding |
| `assets.deferral.register` | `register_deferral` | `entity:manage` | — | — |
| `assets.deferral.settle` | `settle_deferral` | `journal:adjust` | date + all `FA_SETTLEMENT` map books | `fa_deferrals/{deferral_id}` + approval binding |
| `assets.lease.profile.create` | `create_lease_profile` | `policy:manage` | — | — |
| `assets.lease.profile.enable` | `enable_lease_profile` | `policy:manage` | — | `fa_lease_profiles/{profile_id}` + approval binding |
| `assets.lease.register` | `register_lease` | `entity:manage` | — | — |
| `assets.lease.activate` | `activate_lease` | `policy:manage` | — (materializes the schedule; posting runs through `occurrence.post`/`post_due`) | `fa_leases/{lease_id}` |

Command-name constants live at `finance::assets::types::command`
(`ASSET_REGISTER`, `ASSET_CAPITALIZE`, `SCHEDULE_REVISE`,
`OCCURRENCE_POST`, `OCCURRENCE_POST_DUE`, `ASSET_IMPAIR`,
`ASSET_DISPOSE`, `DEFERRAL_REGISTER`, `DEFERRAL_SETTLE`,
`PROFILE_CREATE`, `PROFILE_ENABLE`, `LEASE_REGISTER`,
`LEASE_ACTIVATE`). `contract_version` = `types::CONTRACT_V1` (`1`).

Posting families (`types::source_kind`): `FA_ASSET_ACQUISITION`,
`FA_DEPRECIATION`, `FA_PREPAID`, `FA_ACCRUAL`, `FA_IMPAIRMENT`,
`FA_DISPOSAL`, `FA_SETTLEMENT`, `FA_LEASE` — each posts only into books
covered by an ACTIVE E02 `book_treatment_maps` row for that
`source_kind`; a family with no active map fails closed
(`no_active_treatment_map`), and `ADJUST` rules report
`feature_unavailable(book_adjust_unsupported)` rather than
approximating.

`assets.occurrence.post` / `.post_due` scope books the same way E02's
batch op does — the service pre-reads the map on a read-only pass to
size `PostingScope.book_ids`; the handler re-resolves everything
authoritatively inside the UoW transaction. `post_due` on a
non-`ACTIVE` (COMPLETE/TERMINATED) schedule commits an honest
`{posted: 0}` result — the periodic sweep is a safe no-op.

## 4. Journal events — no projection dispatch

Posting legs run through E02's `posting::legs` primitives —
`run_primary_leg` (a real `BOOK_JOURNAL_ENTRY`, projected like every
other journal) and `run_secondary_leg` (`SECONDARY_BOOK_JOURNAL_ENTRY`,
recorded-but-unprojected). No new event types, **no `command.rs` /
`projections.rs` edit requested**. Provenance lands in
`book_effect_sources` (E02) + `fa_journal_links` + `fa_events` (E03).

## 5. Effect kinds staged by the module (uow `NewEffect.effect_kind`)

`LEDGER_EVENT`, `BOOK_JOURNAL`, `BOOK_EFFECT_SOURCE` (shared vocab,
reused), plus new string vocab `FA_ASSET`, `FA_DEFERRAL`, `FA_LEASE`,
`FA_LEASE_PROFILE`, `FA_SCHEDULE`, `FA_SCHEDULE_VERSION`,
`FA_OCCURRENCE`, `FA_JOURNAL_LINK` — published per command as business
ids + effect rows; no new outbox machinery (`effect_kind` is VARCHAR,
no CHECK). `finance::assets::types::effect_kind` holds the constants.

## 6. Legacy read paths — unchanged

`chart_of_accounts`, `projected_ledger_entries`, `journal_entries`,
`tax_postings`, trial-balance/income-statement/balance-sheet readers —
no edits requested. Primary-book journals project through the normal
path; secondary-book legs live in `book_journals`/`book_journal_lines`
keyed by `book_id` exactly like E02.

## 7. Migration ids requested

| target | id | file |
|---|---|---|
| `tenant_template` | `000144` | `migrations/m20261004_0000ALLOCATE_create_finance_assets.{rs,sql}` |
| `global_catalog` | — | none needed |
