# Finance OS Backend — Design (index)

Design authority: `docs/finance-os/handoff.md` (sections 5–21 are the module
designs) + locked decisions in `docs/finance-os/adr/` + cross-module contracts
in `docs/finance-os/contracts/v1/`.

Key structural decisions (see ADRs for rationale):

- Modular monolith: `apps/core/src/finance/<module>` per the §21 ownership
  table; one ledger authority; worker entrypoint reuses domain services.
- One financial tenant = one legal entity; organizations group entities via
  the global catalog without merging tenant data.
- Event stream = accounting truth; `book_journals` / `book_journal_lines` /
  `book_account_balances` are versioned projections; legacy projection =
  primary book.
- Command kernel: one tenant transaction writes event + projections +
  document transition + receipt + audit + outbox.
- New APIs under `/api/v2/finance/*`; v1/GraphQL/local preserved via
  compatibility adapters.
- Deterministic domain logic; Copilot registers accepted domains as
  constrained tools on the existing runtime.

Do not duplicate this content into module docs — link to the section.
