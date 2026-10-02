# Finance OS Backend — Requirements (index)

Normative requirements live in `docs/finance-os/handoff.md` §4 (invariants
FIN-001…FIN-018) and the per-package specs in §25. This file indexes them in
the repo's EARS-style convention; the handoff text is authoritative.

## Cross-cutting invariants (all modules)

- FIN-001 Tenant confinement — every operation targets one server-resolved tenant.
- FIN-002 Entity/book confinement — a UUID is not authorization.
- FIN-003 Exact arithmetic — decimal/string money, no floats, no silent parse-to-zero.
- FIN-004 Balanced posting — debits == credits per journal/functional currency.
- FIN-005 Atomic business effect — transition+ledger+receipt+audit+outbox commit together.
- FIN-006 Immutable posted facts — corrections are reversals/superseding facts.
- FIN-007 Idempotent commands — same key+payload replays stored result; changed digest conflicts.
- FIN-008 Fresh authorization — revalidate at the execution boundary.
- FIN-009 Approval integrity — executed content == approved content.
- FIN-010 Period integrity — all writers (v1/GraphQL/MCP/AI/schedules) honor period state.
- FIN-011 Truthful outcomes — attempted/approved/submitted/accepted/settled/failed/unknown differ.
- FIN-012 Durable workflow — claims/leases/receipts/approvals survive process loss.
- FIN-013 Read truthfulness — no fabricated zeros; reports disclose scope/freshness.
- FIN-014 No double recognition — settlement/match never re-recognizes revenue.
- FIN-015 Attributed evidence — traceable links, distinct trust levels.
- FIN-016 Migration preservation — existing event bytes/IDs/contracts intact.
- FIN-017 Limited automation — same policies for UI/REST/MCP/AI/schedules.
- FIN-018 Operational honesty — skipped tests/partial states are visible.

## Per-package acceptance

See handoff §25 (`### <ID>` headings) for Deliver/Acceptance/Do-not per work
package. The supplied `Acceptance_Test_Matrix.md` / `acceptance-tests.json`
(136 Given/When/Then scenarios) were not in the provided pack; when supplied
they live at `docs/finance-os/acceptance/` and each task's evidence maps test
symbols to case IDs.
