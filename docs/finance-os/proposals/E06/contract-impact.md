# E06 — Contract impact

## Capability mapping (§8.1 fixed vocabulary)

| Command / read | v1 capability |
|---|---|
| `consolidation.group.*` (create / activate / archive) | `entity:manage` |
| `consolidation.member.*` (add / update / remove) | `entity:manage` |
| `consolidation.mapping.*` (put / retire) | `entity:manage` |
| `consolidation.elimination_rule.*` (create / review / retire) | `entity:manage` |
| `consolidation.run.execute` | `journal:post` |
| reads (`get_group`, `get_run`, `run_drilldown`, `list_runs`) | `report:export` |

All tokens already exist in `authorization::roles::capability` (P05
vocabulary) — **no new capability names, no scope names, no seed rows**.
Note `entity:manage` is intentionally on COMPANY_OWNER-family roles,
not FINANCE_MANAGER: group configuration is entity-administration, not
day-to-day finance ops — matching the `identity`/`commercial` lanes'
use of the same token.

Two authorization invariants beyond the capability gate are enforced
inside the service, not by new vocabulary:

- **Source-membership grant** — `member.add` requires an ACTIVE
  `entity_memberships` row for the actor on the SOURCE entity at add
  time (records `grant_revision` = the source's live
  `authorization_version`). A later grant revocation makes the member
  `MISSING` at run time (`grant_stale` blocker) — group permissions
  can never expand source access.
- **Reviewer SoD** — `elimination_rule.review` refuses
  `principal == created_by`; a rule is usable only when `REVIEWED` by
  a different principal (the `unreviewed_rule_blocks` proof also shows
  self-review denied `FORBIDDEN`).

## Command surface

Twelve new `command_type` strings under the `consolidation.*` prefix
(`finance::consolidation::types::command`); `contract_version` =
`CONTRACT_V1 = 1` — no envelope shape change, no new idempotency
semantics (same `uow::execute` keyed-command pipeline; a replayed
`run.execute` returns the prior receipt and writes nothing).

## Cross-database access surface (new — ADR-07)

`consolidation.run.execute` is the first command that READS another
tenant's tables, and it does so under three explicit constraints:

1. **Read-only, short transactions** — source planes are opened via
   `snapshot::read_source` through `routing::resolve_target` +
   `routing::with_tenant_connection` on the MEMBER's recorded
   `source_tenant_id`, never the caller's schema. Each source read is
   its own committed transaction; the only multi-statement write is
   the group-plane `uow` commit.
2. **No implicit global snapshot** — different databases cannot give
   an atomic multi-plane read, so each source's cutoff is recorded in
   `cons_run_sources` (`book_version`, `head_journal_seq`,
   `observed_at`, `grant_revision_seen`) with an explicit status —
   the coordinated-cutoff policy is the manifest itself, plus the
   `source_stale`/`source_missing` blockers when a member's book head
   or grant has drifted.
3. **No write whatsoever on source planes** — the lane ships DDL for
   the group plane only; subsidiary `book_heads`/`book_journals` are
   proven byte-identical before/after a COMPLETE run (container test),
   and `cons_*` tables do not even exist on source schemas.

## No wire-contract changes

No REST/GraphQL routes, resolvers, or payload shapes are added in this
lane — handlers take typed `Spec` structs; the controller exposes the
command strings through the standard command surface when the
reporting API lands. `cons_runs.status`, manifest `status`, and
journal `kind` vocabularies are VARCHAR+CHECK (tenant-local), so the
envelope/event contracts stay frozen.
