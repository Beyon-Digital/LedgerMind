# E06 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; nothing else in the
lane touches those files. The module compiles standalone today via the
`#[path]`-include shim inside
`apps/core/tests-container/tests/finance_consolidation.rs` — identical
bytes to the post-wiring build (`super::` resolves under
`consolidation`, `crate::` through the test's shim tree).

## 1. `apps/core/src/finance/mod.rs`

```rust
pub mod consolidation;
```

(add the line alphabetically; `finance/consolidation/mod.rs` carries its
own doc-comment.)

## 2. `apps/core/migrations/tenant_template/` — allocate + register

Request: **tenant_template `000140`** (migrations.json head is
`m20261003_000139_create_finance_intercompany`, `next_unallocated`
`000140`). Migration package
`docs/finance-os/proposals/E06/migrations/m20261003_0000ALLOCATE_create_finance_consolidation.{rs,sql}`
— rename `0000ALLOCATE` → the allocated revision, register the `mod` +
`Box::new(...)` lines after the E05 `m20261003_000139` entries in
`apps/core/migrations/tenant_template/src/lib.rs`. The `.sql` is
byte-identical to
`apps/core/src/finance/consolidation/migrations/tenant.sql`
(`include_str!`ed as `consolidation::ddl::TENANT_DDL`; `diff` verified).

DDL is idempotent (`CREATE TABLE IF NOT EXISTS`, `CREATE INDEX IF NOT
EXISTS`, `CREATE OR REPLACE FUNCTION`, `DROP TRIGGER IF EXISTS` +
`CREATE TRIGGER`); VARCHAR+CHECK vocab — no new enum types, no
`CREATE INDEX CONCURRENTLY`. The migration belongs on the GROUP
reporting plane only — it is a tenant-template table family like every
other lane; tenants that never host a consolidation group simply carry
empty tables. Source planes are never touched (`cons_*` absence on
subsidiary schemas is asserted by the container suite).

Nine tables on the group plane:

- `cons_groups` — reporting group config (code, name, reporting
  currency, `rate_version_id` pin, `rounding_account`, status
  DRAFT|ACTIVE|ARCHIVED, version).
- `cons_group_members` — source entity membership: `source_entity_id`,
  `source_tenant_id`, `source_book_id`, `ownership_pct`
  (NUMERIC(7,4), `= 100` enforced in service — bounded treatment),
  `effective_from`/`effective_to`, `grant_revision` (authorization
  version at member-add time), status.
- `cons_mappings` — source `account_number` → group account
  (`ACTIVE|RETIRED`; one ACTIVE per (group, source entity, account)).
- `cons_elimination_rules` — reviewed elimination rules:
  `(debit_account, credit_account)` group-account pair + optional
  corridor filters, `reviewed_by`/`reviewed_at`/`review_digest` —
  `REVIEWED` only via a different principal than `created_by` (SoD).
- `cons_runs` — run head: cutoff date, status
  `COMPLETE|INCOMPLETE`, manifest counts, `command_id` +
  idempotency UNIQUE on `(cons_group_id, idempotency_key)`.
- `cons_run_sources` — the **explicit source manifest**: one row per
  member with `source_entity_id`, `source_tenant_id`, `source_book_id`,
  `book_version`, observed head (`head_journal_seq` at read time),
  `grant_revision_seen`, `observed_at`, `status`
  (`INCLUDED|MISSING|STALE|EXCLUDED|UNMAPPED`) + `status_reason`.
  MISSING/STALE/EXCLUDED rows are first-class manifest entries — a run
  never pretends a source it could not read does not exist.
- `cons_journals` — consolidation journals (`TRANSLATED` per source
  journal, `ELIMINATION` per applied match) with `group_seq` ordering
  and `source_journal_id`/`source_entity_id`/`source_book_id` lineage.
- `cons_journal_lines` — group-account lines carrying BOTH amounts:
  `source_debit`/`source_credit`/`source_currency` + `debit`/`credit`
  in reporting currency (NUMERIC(28,4) strings).
- `cons_eliminations` — one fact per IC pair evaluated: A/B
  `operation_id`, `correlation_id`, `rule_id`, `cons_journal_id`
  (NULL when unresolved), `status` (`ELIMINATED|UNRESOLVED`),
  `reason`, `amount_reporting`, detail JSONB.

Guards mirroring P07/append-only style:

- `cons_run_sources`, `cons_journals`, `cons_journal_lines`,
  `cons_eliminations` are fact tables — `BEFORE DELETE` deny +
  `BEFORE UPDATE` deny (facts are immutable; a corrected consolidation
  is a new run).
- `cons_runs` admits UPDATE only to stamp the terminal `status` +
  counts exactly once (write-once columns enforced by trigger).
- `cons_groups`, `cons_group_members`, `cons_mappings`,
  `cons_elimination_rules` get `row_version` +1 CAS triggers; identity
  fields frozen on rules post-review.

No `global_catalog` migration is needed — all capabilities already
exist (`entity:manage`, `journal:post`, `report:export`); the
controller's **`000005`** slot stays unused.

## 3. Command dispatch table

| `command_type` | handler (`consolidation::service`) | capability | `CommandTarget` |
|---|---|---|---|
| `consolidation.group.create` | `group_create` | `entity:manage` | `cons_groups/{cons_group_id}` |
| `consolidation.group.activate` | `group_activate` | `entity:manage` | `cons_groups/{cons_group_id}` |
| `consolidation.group.archive` | `group_archive` | `entity:manage` | `cons_groups/{cons_group_id}` |
| `consolidation.member.add` | `member_add` | `entity:manage` | `cons_group_members/{cons_group_id}:{source_entity_id}` |
| `consolidation.member.update` | `member_update` | `entity:manage` | `cons_group_members/{cons_group_id}:{source_entity_id}` |
| `consolidation.member.remove` | `member_remove` | `entity:manage` | `cons_group_members/{cons_group_id}:{source_entity_id}` |
| `consolidation.mapping.put` | `mapping_put` | `entity:manage` | `cons_mappings/{cons_group_id}:{source_entity_id}:{source_account_number}` |
| `consolidation.mapping.retire` | `mapping_retire` | `entity:manage` | `cons_mappings/{cons_group_id}:{source_entity_id}:{source_account_number}` |
| `consolidation.elimination_rule.create` | `elimination_rule_create` | `entity:manage` | `cons_elimination_rules/{rule_id}` |
| `consolidation.elimination_rule.review` | `elimination_rule_review` | `entity:manage` (≠ creator — SoD) | `cons_elimination_rules/{rule_id}` |
| `consolidation.elimination_rule.retire` | `elimination_rule_retire` | `entity:manage` | `cons_elimination_rules/{rule_id}` |
| `consolidation.run.execute` | `run_execute` | `journal:post` | `cons_runs/{cons_group_id}:{run_id}` |

Reads (`service::get_group`, `service::get_run`,
`service::run_drilldown`, `service::list_runs`) gate on
`report:export` and read ONLY the group plane's own `cons_*` tables —
drilldown returns the stored lineage columns (source entity/book/
journal ids + line numbers); it does not fan out to source planes.

Command-name constants live at `finance::consolidation::types::command`.
`contract_version` = `types::CONTRACT_V1` (`1`).
`CommandTarget.expected_version` is `None` — config-row concurrency
rides the `row_version` CAS triggers + `uow` command-key idempotency
(same choice as fx/intercompany untargeted commands).

`run_execute` is deliberately NOT registered behind a posting-scope
gate on source books: its single `uow` commit writes only the group
plane's `cons_*` fact tables; source planes are opened read-only via
`snapshot::read_source` in short, separate transactions (ADR-07).

## 4. Effect registration

New `effect::` constants (`CONS_GROUP`, `CONS_GROUP_MEMBER`,
`CONS_MAPPING`, `CONS_ELIMINATION_RULE`, `CONS_RUN`, `CONS_JOURNAL`,
`CONS_ELIMINATION`) emitted as command effects — register the strings
in whatever effect-kind registry the controller keeps (same table as
E05's `IC_*` kinds).

## 5. Capability/scope vocabulary

No new capability names — `entity:manage`, `journal:post`,
`report:export` already exist in `authorization::roles::capability`.
No api-client surface (no REST/GraphQL routes in this lane — the
controller wires handlers when the reporting API lands).
