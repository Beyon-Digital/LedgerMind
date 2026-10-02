# Contract: bound approvals and capability maturity (v1)

Locked in P01. Normative source: handoff §8.2, §8.5, §16.3. Implemented by
P10; consumed by every mutation that can require approval.

## Approval binding

An approval request binds: entity/book, operation, source resource + version,
canonical payload digest, expected versions, amount + currency, beneficiary
ID + revision where relevant, tax/FX/accounting-policy versions, required
approver set/quorum, separation-of-duties rule, expiry, and a structured
impact preview.

- A user cannot approve the same step twice; concurrent decisions resolve
  predictably; requester self-approval is rejected where policy requires
  independent review.
- At execution claim: revalidate resource/approval state, expiry, current
  authority, and the bound digest. Material change → `APPROVAL_STALE` /
  fresh approval required.
- Payee bank-detail change invalidates payment approval (not a warning).
- Revocation: committed effects remain facts; unclaimed effects lose
  authority; already-claimed external effects follow their
  cancellation/settlement contract.
- One shared approval kernel; the existing Copilot proposal flow links
  one-to-one through an adapter — never two divergent approval authorities.
- Baseline: AI money-affecting writes need explicit human approval; no LLM
  grants itself delegation.

## Action descriptors (WorkItem actions)

Stable action ID + command type/version, label/localization key, required
input schema with prefilled provenance values, current eligibility + blocked
reasons, impact preview + risk class + confirmation/approval requirement,
source version + preview digest/expiry. Completing a WorkItem never mutates
the source domain — resolution derives from committed domain results.
