# Proposed ADR-0011 open items: undo after close, readable change, ungated tools

Status: proposed text for owner review, 20 November 2026. **Not applied.**
[ADR-0011](../../../docs/finance-os/adr/0011-policy-bounded-ai-autonomy.md) is
unchanged by this file. Each section below is written to be pasted into the ADR
if the owner accepts it. Evidence is cited so the owner can check it against the
code before signing off. Everything here describes what the AI-first surface
(slices 3a to 3n, `.kiro/specs/ai-first-surface/`) built or chose to leave
alone; none of it widens what Copilot may do.

## 1. Close the open item "How undo behaves once a period containing the action has closed"

Proposed text, replacing the last bullet of "Open items for the Phase 2 spec":

> **Undo is forward-only, so a closed period is never reopened.** Undoing an
> autonomous journal posts a new reversing journal (`journal.reverse`, capability
> `journal:adjust`); the original is never edited. The reversal is dated the
> original's accounting date when that period is open, otherwise today (UTC). A
> person may choose another date, but only in an open period: a date in a period
> that is not open is refused with the period named, and nothing is written. So
> once the period holding the original has closed, Undo lands in the current open
> period and the closed period's figures stay as they were reported. A journal
> can be reversed at most once, by anyone; a second Undo answers "Already undone"
> and writes nothing. A journal that carries tax is not reversed this way ("undo
> it with Correct"), because reversing tax needs netting in the tax report,
> which is Phase 5 work. Undo is person-only: an AI call to it is refused before
> evaluation, and a service principal is refused by the command itself.

Evidence:

- Date rule, refusals and the tax, secondary-book and not-directly-posted
  refusals: `apps/core/src/finance/posting/reverse.rs` (module comment) and
  `apps/core/src/finance/posting/bridge.rs`.
- Person-only: `act_gate::excluded_reason` and `require_user_principal`
  (`finance/commands/principal.rs`).
- Once-only by the state of the records, not by a key: owner decision 16 in
  `design.md`; `tests-container/tests/finance_journal_reverse.rs` and the
  concurrent-undo case in `tests-container/tests/ai_first_surface.rs`.
- Seen working in a browser on 20 November 2026:
  `docs/qa/ai-first-surface-e2e/README.md` (Undo restored both account balances
  to `0.0000` with one reversing journal).

Left open by this text: undo of operations other than a journal post, a draft
and a dispute (no compensator exists or is offered for them; a new compensator
arrives with the tool that needs it, declared on the tool), and tax-aware
reversal.

## 2. Add the decision "Every AI write is shown as a readable change"

Proposed text, as a new numbered decision after item 6:

> **A person always sees what an AI write changes, in words.** Wherever an AI
> write is proposed, held, executed or listed (chat, Needs you, Done for you,
> the AI activity log, web and native) the client shows a readable change built
> by the server from the intent the gate holds: a headline that names the
> subject, before and after for each thing that changes (each account's balance,
> a status, a field), the accounts touched with debit and credit, the tax effect
> or a sentence that there is none, the rule that allowed or held it, and how to
> undo it. Raw JSON is never the default view; the payload sits behind a closed
> "Technical details" disclosure. The rule is derived only from the recorded
> policy decision, the operation and the tool's review class, rendered in words
> by one server function, and is shown to people only: it is never placed in a
> model prompt, a tool result or a run event the model reads. Text a model wrote
> (memo, reason, line descriptions) is shown quoted and labelled as written by
> Copilot. Money is shown as the exact four-digit string with its currency code
> and never passes through a binary float.

Evidence:

- Server: readable change v2 and the rule words (slice 3a), built in
  `apps/core/src/finance/copilot/readable.rs` and stored on the approval; the
  journal path stores the accounts and balances it will change.
- Clients: slice 3b (no raw JSON, money kept as strings), property 29 (money is
  rendered exactly) on web and native.
- Seen in a browser: a held 2500.0000 USD journal read "Cash 250.0000 to
  2750.0000", "Sales revenue -250.0000 to -2750.0000" and "No tax is recorded on
  this journal" (`docs/qa/ai-first-surface-e2e/09-tasks-readable-change-1280-light.jpg`).

## 3. Record the decision on tools that dispatch without the gate

Proposed text, as a new section after "Not authorised by this ADR":

> **Four mutation tools do not pass the gate, and this ADR does not claim they
> do.** `create_tax_code`, `deactivate_tax_code`, `enable_tax_pack` and
> `delete_media` dispatch straight to their services and leave only a
> `TOOL_INVOKED` audit row, with no policy decision and no approval. They are
> callable over MCP `tools/call` and REST `tools/invoke`. Item 6 (every
> autonomous action is visible and reversible) is therefore met for governed
> writes only. For these four, the AI activity log lists each call as "Changed
> without review" and says it cannot be undone from there. The owner decides
> between two follow-ups, each of which changes AI write behaviour and so is
> outside a surface phase: (a) route them through `act_gate` as governed
> commands with a compensator, or (b) withdraw them from REST and MCP. Until
> then, no client, document or ADR text may describe them as reviewed or
> reversible.

Evidence:

- The four tools and their dispatch: `apps/core/src/copilot/tools.rs`
  (`GATE_FORWARDED` lists only `submit_journal_entry` and `post_taxed_entry`;
  a unit test pins this), MCP `tools/call` in `mcp.rs`, REST in `api/mod.rs`.
- The activity log entry for them: slice 3f (`reads/copilot/ai_activity`,
  requirement 6.6); the tool-invocation audit rows have no correlation id or
  outcome, so they cannot be joined to a governed decision without a migration
  and a writer change (deferred in `design.md`).
- Owner decision 15 in `design.md` records the default taken (unchanged tools,
  shown honestly) and the two alternatives above.

## Not proposed here

- Anything that lets a held AI approval be approved by a person. That is the
  gated slice 3G and needs `design-2b.md` T16 (persisted write intents and the
  release executor); `workflow.approval.decide` refuses an APPROVE on a held AI
  approval (`ai_write_has_no_executor`) until then.
- A preset that allows drafts, bills or disputes on their own.
