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

### Sole-approver waiver

`requester_neq_approver` stays the rule everywhere. One narrow exception
keeps one-person workspaces from deadlocking, because there the rule can
never be satisfied. At decide time, a requester may decide their own request
only when all of these hold:

- the approver spec's `sod` is `requester_neq_approver` and the decider is
  the requester;
- the decider is a **user** principal (service principals never get a waiver
  and never count as approvers);
- `quorum` is 1 (a quorum above 1 cannot be met by one person);
- the set of distinct ACTIVE **user** principals eligible for this approval
  has exactly one member and it is the decider. Eligibility follows the same
  rules as the normal check: `memberships` = the listed membership ids that
  are ACTIVE on this entity; `capability` = ACTIVE user memberships whose
  role-derived capabilities (role + granted scopes) include the capability;
  `any_member` = all ACTIVE user memberships. Platform-deactivated users do
  not count. The membership set is read from the catalog in one statement
  during the decision.

If any other user is eligible, the denial is unchanged:
`FORBIDDEN` / `self_approval`, with `next_action` "another eligible approver
must decide this request".

Audit: a waived decision records
`{"rule":"requester_neq_approver","reason":"sole_eligible_approver","eligible_count":1}`
as `sod_waiver` on the (append-only) approval step `actor` JSON and in the
deciding command's audit event `detail`. Decisions that were not waived carry
no such key.

Kill switch: env `FINANCE_SOLO_SOD_WAIVER` (default enabled; `0`, `false`,
`off` or `no` disables). It is read once per process; with it off the
behaviour is the strict rule above, unchanged. Limits: the membership read and
the decision commit are separate database transactions (catalog and tenant
databases), so a membership added in between is not seen by that one decision.

## Action descriptors (WorkItem actions)

Stable action ID + command type/version, label/localization key, required
input schema with prefilled provenance values, current eligibility + blocked
reasons, impact preview + risk class + confirmation/approval requirement,
source version + preview digest/expiry. Completing a WorkItem never mutates
the source domain — resolution derives from committed domain results.
