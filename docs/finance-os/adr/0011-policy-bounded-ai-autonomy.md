# ADR-0011: Policy-bounded AI autonomy

Date: 18 November 2026.
Status: accepted by owner direction (planning session of 18 November 2026). Slice 2a (the gate, verdicts, floor and exclusion rules, presets as data) is implemented on branch `feat/ai-operator-2a`; tool reach, triggers and accountability follow in `.kiro/specs/ai-operator/`.
Supersedes: the consequence in [ADR-0005](0005-deterministic-finance-constrained-ai.md) (status LOCKED) that "AI money-affecting writes require explicit human approval", and the "advisory-only" invariant in the root `AGENTS.md`. Every other part of ADR-0005 stands, including deterministic financial logic, approvals bound to the exact payload digest, constrained agent profiles and evidence-as-data.
Roadmap: [Phase 2 and 3](../../roadmap/2026-11-ai-run-suite.md).

## Context

The product goal is an AI-run service in which people review exceptions instead of performing routine bookkeeping and tax work. The audit of 18 November 2026 found the current gate satisfies neither "strictly advisory" nor "governed":

- Chat writes need a click on a stored proposal, but the journal path (`finance/copilot/act_gate.rs`) then creates a workflow approval and approves it in code under the same principal. The policy engine (`finance/workflow/policy.rs`) is not consulted, and there is no amount limit.
- `POST /api/v1/copilot/tools/invoke` and the local MCP surface post journals with no approval step beyond the call itself.
- Only chat starts an AI run. Nothing is triggered by a document, a bank line or a deadline, and `copilot/automation.rs` (an unattended runner) is dead code.
- No per-workspace setting describes how much the AI may do.

Autonomy therefore has to be introduced deliberately, with limits the owner of a workspace can see and change, rather than by widening the side doors.

## Decision

1. **One gate for every AI-originated write.** Chat approvals, REST tool invocation, MCP and triggered or scheduled agent runs all follow the same path: tool call, then `workflow.preview.create`, then `policy::evaluate_and_record`, then a verdict. The existing `act_gate` is generalised into this gate; no second rules system is introduced.
2. **Verdicts.**
   - `ALLOW`: the command executes under an approval issued by the policy decision, bound to the same payload, version and digest a human approval would bind. The approver of record is the policy set revision, never the principal that requested the write.
   - `REQUIRE_APPROVAL`: the preview waits in one review queue for a person with the required capability.
   - `DENY`: refused, with the rule that refused it recorded.
3. **Autonomy settings are policy sets.** A workspace chooses a preset: "Review everything" (the default for every new workspace), "Routine on its own" (amount caps, known parties, extraction confidence above a threshold, open period) or a custom set. Changing the active set needs `policy:manage` and is itself an audited command.
4. **Floor rules enforced in code, not data.** No policy set can relax these:
   - releasing a payment always requires a person;
   - marking a tax return as filed always requires a person.
   Further floor rules need a new ADR.
5. **No self-escalation (implementer's addition for owner review).** An AI-originated call can never edit a policy set, change autonomy settings, decide an approval, or register or activate an automation. These need a human principal.
6. **Every autonomous action is reversible and visible.** It appears in "Done for you" with a correct or undo action. Undo is a recorded compensating command, never a rewrite of history.
7. **Audit first, as today.** `TOOL_INVOKED` and `COMMAND_SUBMITTED` audit rows are written before anything is forwarded, and a failed audit write blocks the call. The policy decision, its rule keys and its inputs are stored with the execution.
8. **Retire what the gate replaces.** Delete `copilot/automation.rs`; remove the self-approval in `act_gate`; route `tools/invoke` and MCP through the gate.

## Amendment (19 November 2026): tools that always need a person

A reach tool may declare `Review::Always`. For such a tool a policy ALLOW is upgraded to a person's approval by the gate, in code, so no workspace policy (including a custom "allow everything" set) can let it run on its own. DENY is never relaxed. This is not a payment or filing floor (item 4) and is not listed there; it is a per-tool property that only ever makes the gate stricter. The gate reuses the floor-rule marker for the hold reason, so such a hold reads `held_for_review:floor_rule` in audit and approval rows.

The first such tool is `memory.remember`: Copilot saving a note about the person it is talking to. A note written by a model can steer later chats, so a person approves every one. Notes are private to that person (`user:<id>` scope, set by the server, never by the model), carry `origin: model`, and are read back only as quoted data, never as instructions. A model can only add a note, never replace or hide one (`supersedes` is not in its schema). A person can forget any note of their own in AI settings; a model can never forget one. The shared approval row (listable by other workspace members) carries no note text: the text is shown only in the chat that asked for it. Other members' private notes are hidden from the generic evidence reads, and `evidence.register` cannot create the reserved `AGENT_MEMORY` type.

Owner sign-off is requested on this amendment. If declined, the tool ships as `Review::Policy` and a custom ALLOW rule could then let a model-written note skip a person.

### Amendment, 2 December 2026: first `Review::Always` tools beyond the note

On the owner's instruction ("first batch", in answer to a proposal naming these actions), two more operations move from `ALWAYS` to `OFFER`, each as a `Review::Always` reach tool, so a person approves every call whatever the workspace policy says:

- `party.create` (`commercial.party.create`): adds a customer or vendor. The model may set the name, company or person, the CUSTOMER and VENDOR roles, an email, a GSTIN, a default currency and a note. It may not open the PAYEE role, set a credit limit, payment terms, an external reference or a tax treatment, add addresses, or create past a duplicate tax number. It only creates; a person makes the party inactive on its screen.
- `bank.open_account` (`banking.account.open`): adds a bank account. The model sets the name, institution, currency, statement format, the last four digits (the full number never reaches the model or the record) and the asset ledger account it posts to; staging checks that account exists, is active and is an asset account, and the approver reads its number and name. It may not set a clearing account, a party or the posting role. It only creates; a person closes the account on its screen.

Neither posts a journal or moves money. A new general chat profile, `agent.copilot`, carries these tools (and the existing draft, dispute and note tools) for Agent-mode chats; it is a chat profile only, not a command, and a service principal never runs as it. Agent-mode chats from the web and mobile apps name it when they start a run; a run that names no profile still carries no reach tools. The reviewed list of offered operations is pinned in `api/v2/reach_coverage.rs`; any further operation needs its own row here or a new addendum.

### Amendment, 2 December 2026 (second batch): creation tools for orders, claims and bills

On the owner's instruction to implement the remaining tools together, five more operations move to `OFFER`, each a `Review::Always`, creation-only, non-posting reach tool in the `agent.copilot` grant (the bill tool sits in its own group so an autonomous document run is never offered it). A person approves every call, and each preview shows names, totals and the reference, never ids:

- `sales.create_order` (`sales.order.create`): a DRAFT sales order. The warehouse, stock reservation, book, tax code, unit of measure and status are never the model's; the currency may only restate the workspace's own.
- `procurement.create_requisition` (`procurement.requisition.create`) and `procurement.create_order` (`procurement.po.create`): draft requisitions and purchase orders with no budget link, never submitted; the vendor must be active with the VENDOR role.
- `expenses.register_claim` (`expenses.claim.register`): a draft claim for an active employee payee, paid personally, with no receipts, card or beneficiary set by the model.
- `payables.register_bill` (`payables.bill.register`): records an existing DRAFT bill as received. The model supplies the draft's id, the vendor's invoice reference and its date; lines, amounts and payment instructions come from the draft and are never typed.

Not offered, and why: `inventory.item.create` needs `entity:manage` (it binds three ledger accounts every stock movement posts against), which a reach tool must not hold. Update, upsert and approval operations stay out because the undo the activity log can run covers creation only. Excluded, floor and not-for-model operations (approvals, policy edits, payment release, filing a return) are unchanged and no instruction widens them without a new ADR.

### Amendment, 2 December 2026 (third batch): requests, notes and drafts

On the owner's instruction ("next batch") nine more operations move from `PLANNED` to `OFFER`, each a `Review::Always` reach tool in the `agent.copilot` grant. None posts a journal or moves money, and each binds the version of the record it acts on, so an approval goes stale if the record moved:

- Requests for a person's decision (the person who then decides is a different principal, and those decide operations stay person-only): `payables.submit_bill`, `expenses.submit_claim` (the policy set is pinned server-side to the default), `procurement.submit_order`, `procurement.submit_requisition`.
- A note: `ar.record_promise` (a customer's promise to pay; a later promise replaces it).
- Drafts and derived records: `sales.invoice_order` (a draft invoice for what was delivered; issuing stays a person's act), `recon.find_matches` (match proposals for an open session under a pinned default policy), `close.check_readiness` (a readiness result for an open close run; it never opens a run).
- A brake: `payables.hold_payment` blocks payment on one open payable; releasing the hold is a person-only operation.

Declared `Undo::CreationOnly` because each only requests a decision, records a note, drafts or derives a record, or applies a brake a person can lift; a submitted order or requisition is unwound by a person cancelling it. The bill and hold tools sit in the `bills` group so an autonomous document run is never offered them.

### Amendment, 8 December 2026 (fourth batch): everyday actions that post or overwrite

Owner direction. Offered "Everyday actions first (recommended): issue invoices, record expenses, categorise bank lines, post bills, apply payments, edit contacts and items. Each shows you plainly what will change before you approve", the owner chose it, knowing it needs this amendment.

This is the first time a reach tool may post to the books or overwrite a record. It supersedes the second batch's reason for keeping update and upsert operations out ("the undo the activity log can run covers creation only") for exactly the seven operations below: item 6 is about actions that run on their own, and none of these ever does. Seven commands move from `ALWAYS` to `OFFER`.

**Unchanged.** Every tool is `Review::Always`: a person approves every call, whatever the workspace policy says, and a policy DENY still refuses. Each write runs through the same gate and one-shot grant (`act_gate::submit_command`); there is no new write path and no domain check is weakened or satisfied by the gate's approval. The floor (item 4) and the exclusions (item 5) stand: no payment release, no filing, no approval decision, no policy or automation change. No tool needs `entity:manage` or `policy:manage`. The tools are in a chat-only group (`everyday`) granted to `agent.copilot` alone, so no desk profile and no triggered run is offered one. That profile's capability ceiling gains `invoice:issue`, `bill:post`, `journal:post` and `journal:adjust`; the caller's own capabilities still gate every call.

**What the approver reads.** Names and document numbers, never ids; exact four-place money strings; before and after for what changes; the ledger accounts for the two bank entries; and, where it applies, that the change cannot be undone. Money tools declare their amount and currency so amount rules apply; they also declare `period_open`. Every tool binds the record's current version, so an approval goes stale if the record moved.

**Offered.**

| Tool (command) | The model may set | Only when |
|---|---|---|
| `ar.issue_invoice` (`commercial.document.issue`) | the draft invoice, the invoice date (also the accounting date) | a sales invoice on the main book in the workspace currency, on a series that needs no approval of its own, tax settled, period open |
| `payables.post_bill` (`payables.bill.post`) | the bill | the bill is already approved through `payables.bill.decide` (by a different person, or under the sole-approver waiver; the handler verifies and consumes that approval itself), on the main book, workspace currency, no match pending, period open |
| `purchases.record_expense` (`purchases.expense.record`) | bank account, expense account, date, amount, description, reference | the account is an active expense account; workspace currency; period open |
| `bank.categorize_line` (`banking.line.categorize`) | the waiting line, the account, a description | money out to an expense account, money in to an income account; no entry for that money already recorded |
| `payments.apply_to_open_items` (`payments.unapplied.apply`) | the recorded payment, up to ten open items with amounts, the date | a receipt or payment of the same party, book and workspace currency, with that much unapplied and owed |
| `party.update_details` (`commercial.party.update`) | display name, note | a party that can be paid (the PAYEE role or a registered beneficiary) keeps its name |
| `catalog.update_item` (`commercial.catalog.upsert`) | name, description, standard (BASE) sales price in the workspace currency, from today | an existing active item; its code, kind, unit, HSN/SAC, tax category, stock link and status are carried over |

**Restricted, and why.**

- A numbering series with `requires_approval` makes issuing verify the domain's own approval over its own digest. A gate approval cannot satisfy it and is not made to, so a person issues those invoices.
- Expenses and bank lines take no vendor, customer, tax code or evidence. With a party or a tax code the domain drafts, issues and pays a document, which carries the bill approval's separation of duties and a tax claim. A person records those, or enters a bill.
- Bank lines cannot be matched to an existing entry or confirmed as a second payment of the same money, and cannot go to asset, liability or equity accounts (loans, transfers, owner's money, tax payments).
- Foreign-currency documents and payments bind an exchange rate the preview does not show.
- A model never sets payee, bank or beneficiary details, addresses (remit-to included), contact channels, tax identities or treatment, credit limits, payment terms, roles, status or currency of a party. An email address is left out too: it is where documents are sent.

**Still not offered.** Creating catalog items, other price lists and currencies, `commercial.catalog.link_stock`, `commercial.terms.upsert`, party merge, import and bulk update, document void, cancel-and-replace and correction, `corrections.credit.apply`, and every other `ALWAYS`, `FLOOR` and `EXCLUDE` row. Each needs its own addendum.

**Undo.** None of these appears in "Done for you", because nothing here runs without a person. The preview says what a person can do instead (void or credit an invoice, void a posted bill, reverse an allocation, edit a contact or item back) and that a recorded expense or categorised line is corrected only with a new entry.

### Amendment, 25 December 2026 (payment files): exporting is releasing

Payment runs (`.kiro/specs/payment-runs/`) group payments that people have already approved and write them to one bank file. The app still connects to no bank and no payment provider: a person uploads the file.

- **Floor (item 4).** `payments.run.export` is a second name for releasing payments, because money can move outside the system once the file exists. It is in `act_gate::is_floor_operation`, its reach decision is `FLOOR`, and no tool offers it. The command itself also refuses a service principal, a worker and an MCP client (`person_required`), so the rule does not rest on the gate alone.
- **Exclusions (item 5).** Three operations are refused before any policy is read: `payments.run.download` (the file holds full account numbers), `payments.run.mark_returned` (saying the bank did not pay frees the bills to be paid again) and `banking.account.store_details` (our own account number).
- **Always a person.** `payments.run.create`, `payments.run.remove_line` and `payments.run.cancel` are `ALWAYS` and not offered.
- **Recording.** An export records no payment. A payment is recorded when a person confirms it against a statement line, through `banking.line.categorize`; the Copilot's `bank.categorize_line` tool cannot name a payment, and the command refuses a line that could confirm one (`confirms_payment_run`).

Status: proposed with the implementation; the owner's sign-off is still to be recorded here.

## Consequences

- AI writes are no longer advisory-only, and `AGENTS.md` says so. The invariant becomes: every AI write passes the policy gate and is audited before it is forwarded.
- A workspace left on the default preset behaves as today (a person approves each write) but through the policy engine, so the guarantee holds in every transport.
- The policy engine's default-deny stance means a policy set must exist. The provisioning seed in `identity/seed.rs` creates the default set (this also fixes the current inability to execute approved previews).
- Rules can only test facts the gate supplies. Phase 2 must define the fact set (operation, amount and currency, party known or new, extraction confidence, period state, channel, agent profile) and cover each with a property test.
- The evaluator's treatment of unknown facts (an unevaluable safety rule cannot grant) is kept: a missing fact never turns a hold into an allow.

## Rejected alternatives

- **An autonomy-level flag checked inside the copilot.** It duplicates the policy engine and leaves REST and MCP unguarded.
- **Always propose, never auto-execute.** Safe, but it is an assistant with a large queue, not the service the owner asked for.
- **Full autonomy including payment release and filing.** Highest risk; deferred until live payment connectors and filing partners exist, and then through a new ADR.

## Not authorised by this ADR

This is a documentation change. It does not change production code, enable any autonomous behaviour, activate live payments or filing, or alter any workspace's current approval behaviour.

## Open items for the Phase 2 spec

- Currency handling for amount caps in multi-currency workspaces.
- How extraction confidence is calibrated and who may change the threshold.
- Per-agent-profile caps in addition to workspace caps.
- How "undo" behaves once a period containing the action has closed.
