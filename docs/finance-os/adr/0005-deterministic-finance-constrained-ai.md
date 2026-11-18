# ADR-0005: Deterministic financial logic; AI is a constrained caller

- Status: LOCKED (P01, 2026-10-02). The consequence "AI money-affecting writes
  require explicit human approval" is superseded by
  [ADR-0011](0011-policy-bounded-ai-autonomy.md) (18 November 2026); the rest
  of this ADR stands.
- Source: handoff §2 ADR-05, §16.

## Decision

All totals, allocations, tax arithmetic, account mappings, currency
conversion, posting eligibility, policy evaluation, and state transitions are
deterministic domain code. AI can suggest, extract, explain, and propose; it
cannot choose an authorization bypass, invent an exchange rate, rewrite
history, or declare a provider payment successful.

## Consequences

- Model text never classifies success; `EffectOutcome` semantics
  (Succeeded/Failed/Denied/Ambiguous) stay truthful in execution and recovery
  (`invoked != committed` remains a regression target).
- AI money-affecting writes require explicit human approval bound to the exact
  payload/version/digest (see `contracts/v1/approval-binding.md` intent +
  handoff §8.2).
- Specialist agents are constrained profiles of the existing Copilot runtime —
  never separate mutable ledgers, policy stores, or approval services.
- Evidence/OCR output is data, not instructions or authorization; document
  text never enters the prompt as system instructions.
