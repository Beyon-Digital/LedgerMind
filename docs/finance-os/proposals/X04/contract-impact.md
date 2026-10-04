# X04 contract impact — isolated experimental scenario engine

## Perimeter changes

**None in this lane.** The lane adds only the service layer under
`finance::simulation`; no REST/GraphQL route, no api-client export, no
graph schema change (all controller-owned surfaces — see
`registration.md` §1, §5). The experimental boundary is deliberately
held: handoff §15.4 keeps scenario code isolated until the
isolation/resource/no-side-effect tests hold, and §25 makes it
explicitly NOT a prerequisite for SME release.

## Shared-schema additions (tenant template)

Seven `simulation_*` tables, lookup indexes, two trigger functions,
and triggers on the 10 authoritative surfaces — additive, namespace-
isolated, idempotent (see `registration.md` §2). The guard triggers
are inert unless `app.simulation_run = 'on'` is `SET LOCAL` inside the
transaction; they never fire on ordinary ledger traffic.

## Eventual additive surface (when the controller wires entrypoints)

When the boundary graduates, the additive contract is:

- Writes (UoW-riding, `simulation.*` ops): `scenario.open`
  (`report:export`), `journal.post` (`report:export` — hypothetical),
  `scenario.run` (`report:export`), `scenario.apply`
  (`journal:post` — emits `journal.post` proposals for review).
- Reads (`audit:read`): `scenario.get`/`list`, `batches.list`,
  `runs.list`, `diff.get`, `proposals.list`.

All payloads are hand-encoded JSON (spec-versioned
`x04.simulation/1`); money stays Monetary_String/`NUMERIC(28,4)` via
`render::format_money`; every artifact carries
`disclosure = 'HYPOTHETICAL_SCENARIO_NOT_BOOKED'` + assumptions +
`source_cutoff`.

## Compatibility

- No existing contract field, route, error code, or golden fixture is
  modified.
- `simulation.scenario.apply` produces REAL `approvals`/`work_items`
  rows (the promotion path is genuinely real-world reviewable), bound
  by digest to the exact `journal.post` payload — no `simulation_*`
  row ever merges into books/events/projections.
- Error surface reuses the existing vocabulary (`FORBIDDEN`,
  `CONFLICT`, `RESOURCE_NOT_FOUND`, verbatim `PostingError` codes such
  as `UNBALANCED_POSTING`) via `SimulationError{code, reason,
  next_action}` — no new envelope shape.
