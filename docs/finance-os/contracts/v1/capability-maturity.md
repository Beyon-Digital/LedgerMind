# Contract: capability maturity vocabulary (v1)

Locked in P01. Source: handoff §0.2, §17.1, ADR-0009. Used by
`/api/v2/finance/capabilities`, docs, and gate evidence.

## Levels

| Level | Meaning |
|---|---|
| `unavailable` | Not implemented — must not appear in `/capabilities`; calls return `FEATURE_UNAVAILABLE`. |
| `scaffold` | Schema/types exist; behavior not accepted. Never advertised. |
| `sandbox` | Works against deterministic fakes/sandbox connectors; no live effects. |
| `accepted` | Passed its task acceptance + gate evidence on the integration branch. |
| `activated` | Explicitly enabled for a deployment after the relevant provider/profile/license/security review. |

## Rules

- A capability is advertised only at `accepted` or `activated` and only within
  its declared scope (entity/book/profile).
- `sandbox` never implies live money movement, statutory filing, or e-invoice
  submission.
- Downgrading/removal is a contract change (contract_version bump + dependent
  task list).
- Tests never require live credentials; a capability needing live providers
  stays `sandbox` until activation approval (R03 lane).
