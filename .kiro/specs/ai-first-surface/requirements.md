# AI-first product surface (roadmap Phase 3)

Scope: gaps B7 and A5 from [the roadmap](../../../docs/roadmap/2026-11-ai-run-suite.md) ("Phase 3: AI-first product surface"). Governing decisions: [ADR-0011](../../../docs/finance-os/adr/0011-policy-bounded-ai-autonomy.md) (policy-bounded autonomy, including item 6: every autonomous action is visible and reversible) and [ADR-0012](../../../docs/finance-os/adr/0012-shared-design-system-migration.md) (shared design specification; docked Copilot at 1280px and up; native adopts the palette in Phase 3). Continues [ai-operator](../ai-operator/requirements.md) (Phase 2), whose gate, reach tools, readable preview and trigger runs this phase puts in front of people.

This phase is a surface. It adds no new AI write path, widens no preset, changes no floor rule and adds no tax logic. Where a requirement depends on Phase 2 work that is not on `main` yet, the dependency is named and the requirement is written so the default (missing) state is the safe one. Revised after adversarial review; see "Review resolutions" at the top of design.md.

Constraints that bind every requirement:

- Exact money. Amounts travel as decimal strings rendered by `render::format_money` (4 fractional digits, no grouping, render.rs:27-42) and are shown with tabular numerals. No client parses an amount into a binary float.
- One gate for governed writes. Every governed AI write still goes through `finance/copilot/act_gate.rs` (`submit_journal`, `submit_command`). Nothing in this phase adds an AI write path or executes an AI write by another path. Payment release and marking a return filed stay with a person (`act_gate::is_floor_operation`, act_gate.rs:120). An AI call can never edit a policy set, decide an approval, change autonomy settings, or undo or acknowledge AI work (`act_gate::excluded_reason`, act_gate.rs:104, extended here), and every new person-only command also refuses a non-User principal (`Principal::ServicePrincipal`, `finance/authorization/types.rs:49-52`), because `excluded_reason` runs only inside the gate.
- Known gap stated, not hidden. Four mutation tools on `main` dispatch straight to services and never reach the gate: `create_tax_code`, `deactivate_tax_code`, `enable_tax_pack` and `delete_media` (`copilot/tools.rs:224-300, 370-380`, dispatch at :1061-1127 and :1229-1236), callable over MCP `tools/call` (`mcp.rs:164-172`) and REST `tools/invoke` (`api/mod.rs:685-692`). They leave only a `TOOL_INVOKED` audit row (`copilot/tools.rs:867`). This phase shows them in the AI activity log (6.6) and says they cannot be undone from there; it does not claim they are reviewed or reversible. Routing them through the gate is an owner decision deferred out of this phase.
- Append-only history. Undo is a recorded compensating command; no posted journal, issued document, receipt, audit row, policy decision or approval step is rewritten.
- Tenant isolation through `db::routing`; every new read and command is tenant-scoped and, where the source is owner-scoped today (chat proposals, trigger runs: `copilot/conversations/store.rs` `owner_user_id` predicates), stays owner-scoped.
- Idempotency. Every new command runs through the canonical unit of work (`uow::execute`) with the client's idempotency key, under its replay contract (same key, same payload and same principal replays; otherwise refused, `finance/commands/uow.rs:697-704`). Once-only outcomes (undo, review, reject) are enforced by the state of the records, never by a key the server invents or a client can claim.
- Prepare and export only: no live bank feed, no filing partner, no live payment release, no outbound email or push notification (Phase 7).
- New tables and indexes only as new tenant-template migrations; `tests-container/tests/schema_diff.rs` extra-table list updated for each new table; the golden parity suite stays green; no new financial `/api/v1` route and no new v1 route at all.
- India first: copy, examples and seed data assume INR and the Indian GST return; nothing is India-only in code except where an existing India-only surface is reused (the GST return panel).
- UI follows `/Users/jai/.agents/DESIGN.md` and `/Users/jai/.agents/skills/frontend-design-spec/SKILL.md`, including its visual references in `docs/design-refs/` (tokens only, Radix primitives from `@finops/ui/primitives`, Lucide icons, one primary action per view, status never by colour alone, no raw JSON by default).

## Glossary

- **Governed AI write**: a write whose approval row has `proposal_ref` starting `copilot:` (set by the gate, act_gate.rs:1312 and :1093) or whose policy decision's `input_facts` carry `agent_channel` (act_gate.rs:416).
- **Ungated AI tool call**: a `TOOL_INVOKED` audit row naming one of the four mutation tools above. It has no policy decision and no approval.
- **Held AI approval**: a `REQUESTED` approval with a `copilot:` `proposal_ref`. On `main` nothing runs its write after a person approves it (no executor for REST, MCP or a chat separation-of-duties hold: act_gate.rs:1350-1358, :1387-1392; `design-2b.md:29`).
- **Done for you**: governed AI writes that executed with no person's click, because the workspace policy allowed them: the approval's `approver_spec.decider` is `policy` (act_gate.rs:1288) and the approval was consumed by a succeeded command receipt. On `main` only REST and MCP writes can be here; chat writes always carry a person's click (`Origin::Human`, act_gate.rs:73-75, :94-96).
- **Needs you**: everything waiting on the signed-in person: workflow approvals they are eligible to decide, their own pending chat and trigger proposals, pending AI suggestions, failed or expired automatic AI tasks of theirs, and open work items they can act on.
- **Coming up**: dated things ahead: bills and invoices falling due, approvals and proposals about to expire, period ends, and documents the books expect but have not received.
- **Compensator**: the existing or new command that reverses one kind of AI write (journal post: `journal.reverse`, new; draft document: `commercial.document.discard`; dispute: `receivables.open_item.resolve_dispute`).
- **Compensated**: the record itself shows the compensation (a journal with `reversal_of` pointing at the original; the draft no longer exists; the open item is no longer disputed). This, not any follow-up row, decides whether an item reads as undone.
- **Record context**: a reference (`ContextRef`, `copilot/conversations/types.rs:204`) to the record a person is looking at, sent with a Copilot message and, for the resolvable kinds in 7.4, resolved server-side into quoted data for the model.
- **Readable change**: the server-built description of a proposed or executed write (headline, before and after, accounts touched, tax effect, the rule that allowed or held it, how to undo it), never raw JSON.

## 1. Done for you (B7, ADR-0011 item 6)

1.1 WHEN a person opens Home THEN the system SHALL show "Done for you": every governed AI write executed in the last 30 days without a person's click, newest first, each with its readable change, when it ran, the channel that started it (tool call over REST, MCP, or an automatic task once ai-operator 2c lands), the rule that allowed it, and its current state in words (done, reviewed, undone, reversed separately). Chat writes never appear here, because a person's click decided them; they appear in the AI activity log.

1.2 An item SHALL appear in Done for you if and only if its approval was decided by a policy decision (`approver_spec.decider = "policy"`), carries an AI `proposal_ref`, and its command receipt succeeded. A write a person approved, a held write, a refused write and a failed write SHALL NOT appear there (they appear in the AI activity log, section 6).

1.3 WHEN a person chooses Undo on an item THEN the system SHALL run the item's compensator as that person, through the person-only command `agent.activity.undo` with the client's idempotency key. The original records SHALL stay byte-identical. Undo SHALL take effect at most once whatever the number of clicks, people or keys: when the record is already compensated, Undo SHALL change nothing and SHALL answer "Already undone" with who and when. The item SHALL read "Undone" (who, when, link to the compensating record) only when the record is compensated; when it was compensated outside Undo (for example a person reversed the journal themselves) it SHALL read "Reversed separately".

1.4 WHEN the item is a posted journal THEN Undo SHALL post a reversing journal: each line's debit and credit swapped (transaction and functional amounts), amounts exactly equal, the same accounts, currency and `dimension_set_id`, `reversal_of` set to the original, dated in an open period. The default date SHALL be the original's accounting date when its period is open, else today; a person MAY choose another date in an open period. A date in a period that is not open SHALL be refused with the period named, nothing SHALL be written, and the person MAY retry with another date. A journal SHALL be reversible at most once. A journal with any line carrying a tax snapshot SHALL NOT be reversed in this phase: Undo SHALL say "This journal carries tax; undo it with Correct" and write nothing (reversing tax needs tax-report netting, which this phase does not add).

1.5 Undo and "Looks right" SHALL be person-only: an AI-originated call to either SHALL be refused before evaluation (`excluded_reason`), and a call by a non-User principal SHALL be refused by the command itself. Undo SHALL require the compensator's own capability (`journal:adjust` for a journal reversal, `bill:draft` or `invoice:draft` for discarding a draft, `payment:record` for resolving a dispute; `finance/commands/authority.rs:196-198, 844-846`). A person without it SHALL see why Undo is unavailable.

1.6 WHEN a person chooses Correct on an item THEN Copilot SHALL open with that item and its record as context (section 7), so any correction is a new proposal through the gate. Correct SHALL NOT change anything by itself.

1.7 WHEN a person chooses "Looks right" THEN the item SHALL be recorded as reviewed (who, when) append-only, at most once per item (a later click by anyone changes nothing and shows who reviewed it), SHALL drop out of the unreviewed count, and SHALL stay listed (as reviewed) until it ages out of the 30-day window.

1.8 WHEN an item's write kind has no compensator yet THEN the item SHALL say so in words ("Undo is not available for this kind of change; use Correct") and SHALL still offer Correct and "Looks right".

## 2. Needs you: one review queue (B7, A5)

2.1 WHEN a person opens Home or Tasks THEN the system SHALL show "Needs you" from one server read that merges, for that person only: workflow approvals in `REQUESTED` state they are eligible to decide; their own pending chat proposals; their own trigger-run proposals awaiting approval and their own failed or expired automatic tasks (once ai-operator 2c-8 is on `main`); pending AI suggestions; and open work items they can act on (2.10). Home SHALL show the first five and a count; Tasks SHALL show all of them, paged.

2.2 An approval SHALL appear in a person's Needs you if and only if the approval's `approver_spec` admits them by the same rule the decision command enforces (`workflow/approval.rs` `check_eligibility`, approval.rs:937). An approval they requested under a separation-of-duties rule SHALL appear with the words "Another person must decide this" and no decide buttons, unless the sole-approver waiver applies.

2.3 A chat or trigger proposal SHALL appear only for the person who owns its conversation or run. No read SHALL list another member's proposals, and nothing SHALL cross workspaces.

2.4 Each underlying item SHALL appear once: an approval and the work item created with it (`approvals.work_item_id`) SHALL be one row; a proposal and the held approval it produced SHALL be one row.

2.5 WHEN a row can be decided inline THEN its approve and reject actions SHALL use the existing deciding path for that kind (bill: `payables.bill.decide`; generic approval that is not a held AI approval: `workflow.approval.decide`; chat or trigger proposal: `POST /api/v1/copilot/proposals/{id}/approve|reject`; suggestion: accept or reject, 2.6). A row whose decision belongs to its own screen (payment release, expense claim, purchase order, as `features/tasks/decisions.ts:165-186` classifies them) SHALL link there instead. A hold whose operation is a floor operation (`is_floor_operation`) SHALL say "Releasing a payment always needs a person" or "Marking a return filed always needs a person"; a hold from a review-always tool SHALL say "This kind of change always needs a person".

2.6 WHEN a person accepts a pending AI suggestion THEN the suggestion SHALL move `PENDING` to `ACCEPTED` once its journal has been submitted through the gate, and SHALL then leave Needs you; a second accept (any person, any time) SHALL be refused without submitting anything. WHEN a person rejects a pending AI suggestion THEN the system SHALL record the rejection durably (`PENDING` to `REJECTED` once) through a new person-only v2 command `agent.suggestion.reject` run through `uow::execute`, replacing today's session-only "Not now" (`decisions.ts:409-440`). Accepting a rejected suggestion and rejecting an accepted one SHALL be refused and change nothing.

2.7 Each row SHALL show who or what asked (a person's name, "Copilot in your chat", "Copilot, automatically", "an automation"), when, the exact amount with its currency code, the readable change (section 3), and why it is waiting (policy hold, floor rule, review-always, extraction needs checking, failed).

2.8 WHEN the persisted write intents and Held-approval release executor of `design-2b.md` T16 (`design-2b.md:175, :505`; ai-operator Slice 2) and 2c-11 are on `main` THEN held AI writes (trigger, REST and MCP) SHALL appear in Needs you for every holder of the capability the verdict names, and approving there SHALL release them through that executor only. Until then trigger writes stay owner-only proposals (the documented 2c deviation), and this phase SHALL NOT build a second release path.

2.9 Until 2.8's executor exists, a held AI approval SHALL NOT be offered for approval anywhere: Needs you SHALL show it with Reject and "Ask Copilot to do it" (opens Copilot with the item as `ai_action` context, where the person's own approval of a new chat proposal runs it through the gate), and the words "Approving here would not run it". `workflow.approval.decide` SHALL refuse an APPROVE on a held AI approval (`ai_write_has_no_executor`) and change nothing; REJECT SHALL keep working. The gate's own internal decide calls (act_gate.rs:1363-1381) SHALL be unaffected.

2.10 A work item SHALL be listed for a person when it is `OPEN` or `BLOCKED`, not snoozed past now, not claimed by someone else under an unexpired lease, and either none of its `available_actions` names a registered operation (`authority::policy_for`, authority.rs:1003) or the person holds the capability of at least one that does.

## 3. Proposals as readable changes (B7)

3.1 WHEN any AI write is proposed, held, executed or listed THEN every client SHALL show its readable change and SHALL NOT show the raw payload by default. The raw payload MAY sit behind a closed "Technical details" disclosure. The fallback that prints `JSON.stringify(preview)` when no readable preview exists (`features/ask/AskProposalPages.tsx:83-90, 231-249`) SHALL be removed.

3.2 The readable change SHALL contain: a headline naming the subject by name (never a bare id); before and after for each thing that changes (a balance, a status, a field); the accounts touched with debit and credit amounts, or an explicit sentence that no ledger account is touched; the tax effect (net, tax and total, by tax code where known) or an explicit sentence that there is none; the rule that allowed, held or refused it (3.4); and how to undo it (from the tool's own `Undo` declaration, `reach/tool.rs:33-40`, or the journal compensator).

3.3 WHEN the write is a journal post through `act_gate::submit_journal` THEN the approval SHALL carry a readable change built from the bridged intent: account names and numbers, debit and credit per line, totals, accounting date and period, each account's balance before and after, and tax accounts called out (accounts mapped to the `TAX_PAYABLE` or `TAX_RECEIVABLE` role in `account_role_mappings`, never inferred from names). Today this path stores an empty preview (act_gate.rs:1311).

3.4 The rule shown SHALL be derived only from the recorded policy decision (`policy_decisions.outcome`, `matched_rules`, `explanation`), the operation (`is_floor_operation`) and the tool's review class (`Review::Always`), rendered in words by one server function shared by every read, with any cap re-rendered through `format_money`: for example "Done on its own: Post journals up to 5000.0000 INR in an open period", "Held: every action waits for a person (Review everything)", "Held: releasing a payment always needs a person", "Held: this kind of change always needs a person", "Refused: writes into a period that is not open".

3.5 The rule text, caps and rule names SHALL be shown to people only. They SHALL never be added to a model prompt, a tool result or a run event the model reads (the 2b invariant).

3.6 Free text written by a model (memo, reason, line descriptions) SHALL be shown quoted and labelled as written by Copilot, never as system copy.

## 4. Coming up (B7)

4.1 WHEN a person opens Home THEN the system SHALL show "Coming up" for the next 14 days (and anything already overdue, marked "Overdue" in words): customer invoices and supplier bills falling due (from `ar_open_items` and `ap_open_items` by `due_date`), approvals and AI proposals about to expire, the end of the current open fiscal period, and expected documents (4.2).

4.2 An expected document SHALL be derived deterministically from the books, never by a model: (a) a supplier with a registered bill (`ap_bills`, any lifecycle except `CANCELLED` and `DUPLICATE`) whose `vendor_invoice_date` falls in each of the previous three calendar months, none of whose registered bills (posted or not) has a `vendor_invoice_date` in the current month, once today's day of month passes the median day of those three bills; (b) an active bank account with no `bank_imports` row in status `COMMITTED` whose `committed_at` is within the last 35 days. Each SHALL say why it is expected in one sentence and offer "Hand Copilot the document" (7.7).

4.3 Tax filing deadlines SHALL come from a deadline source interface that Phase 5e's filing calendar implements; this phase SHALL ship the interface and no statutory calendar. Until 5e lands, Coming up SHALL show no tax deadline rather than a guessed one.

4.4 Items SHALL be ordered by date, then by kind, then by id, and SHALL be identical for the same books and date. Amounts SHALL be exact strings with their currency code; dates are the workspace's local date.

4.5 Each item SHALL open its record, and each record-backed item SHALL offer "Ask Copilot" with the record as context.

## 5. Autonomy settings (B7, ADR-0011 item 3)

5.1 WHEN a person opens AI settings THEN the system SHALL show an "Autonomy" section stating, in words, which preset is active, what the AI may do on its own under it (for Routine: the cap and currency), what always needs a person (the floor rules and every review-always tool), what the AI can never do (the excluded set), who changed it last and when. The active set SHALL be called "Review everything" or "Routine on its own" only when its default effect and its `rules_digest` equal exactly what the matching preset builder produces (for Routine, with the cap and currency read from the set); any other set SHALL be called "Custom".

5.2 WHEN a holder of `policy:manage` chooses a preset THEN the system SHALL apply it through one new person-only command, `workflow.policy.apply_preset`, which builds the set with `presets::review_everything` or `presets::routine_on_its_own(cap, currency)` (presets.rs:42, :59) and activates it as the workspace's `default` set in one unit of work, audited like any command. `expected_policy_revision` SHALL be required; the command SHALL refuse a missing or stale one without changing anything.

5.3 Choosing "Routine on its own" SHALL require a positive cap with at most four fractional digits in the workspace base currency, entered as text; the server SHALL canonicalise it through `format_money` before building the rule name and condition; the confirm dialog SHALL state in words what will start happening on its own and what will not.

5.4 A person without `policy:manage` SHALL see the section read-only, with who can change it. An AI-originated call to `workflow.policy.apply_preset` SHALL be refused by the existing `workflow.policy.` prefix rule (act_gate.rs:105), and a non-User principal SHALL be refused by the command.

5.5 A Custom set SHALL be shown read-only (its rules in words via 3.4's renderer); this phase SHALL NOT add a custom rule editor.

5.6 Changing the preset SHALL affect only writes evaluated after the change; held approvals and recorded decisions SHALL keep the revision they were judged by.

## 6. AI activity log (B7)

6.1 WHEN a person opens the AI activity log THEN the system SHALL list the workspace's AI write attempts, newest first, from the recorded trail, with: when, channel, tool or operation in words, amount, outcome in words (done on its own, approved by a named person, approved but not run, rejected by a named person, held and waiting, refused with rule, stopped before review, failed, undone, reversed separately), and a link to the record.

6.2 The log SHALL be filterable by outcome, channel and date range, and paged by a stable cursor.

6.3 The unit of an entry SHALL be the write attempt: each approval with an AI `proposal_ref` SHALL be exactly one entry together with its decision, steps, receipt and follow-ups. A recorded AI decision with no approval (a DENY, or a stop before the approval was requested) SHALL be one entry per decision; because identical attempts share a decision id (`digest.rs:47-62`, `policy.rs:931-951`), such an entry SHALL say "identical attempts are shown once".

6.4 The log SHALL show an entry only to a person holding the read scope of the entry's domain (`ledger:read` for ledger, receivables, payables and documents; `tax:read` for tax; `media:read` for media). A private memory note (`agent.memory.record` in a `user:` scope) SHALL appear only to its owner, and never with its text in the shared row (ADR-0011 amendment).

6.5 The log SHALL be read-only; nothing on it changes state except the Undo, Correct and "Looks right" actions it shares with Done for you.

6.6 Ungated AI tool calls SHALL appear in the log as "Changed without review: {tool in words}", with when and who started it, outcome "not recorded", and "Undo is not available" (the audit row records the call before dispatch and nothing after, `copilot/tools.rs:855-875`). The set of such tools SHALL be one constant tested against the tool catalogue so a new ungated mutation tool cannot be missed.

## 7. Copilot on every screen (B7)

7.1 At a viewport of 1280px and wider, the app shell SHALL offer Copilot as a docked side panel (surface fill, 1px left border, resizable, 48px header with title and actions) that reserves content width and stays open across navigation. Below 1280px, opening Copilot SHALL navigate to the full-page Copilot (`/app/ask`) and back returns to the record. The open or closed state and width MAY be remembered per viewer in local storage only.

7.2 Every screen SHALL show a Copilot entry in the shell header (a labelled control, `aria-label` when icon-only, keyboard shortcut). It SHALL NOT be a second filled primary button: each view keeps one primary action (DESIGN.md). The panel's composer send button is that panel's primary action.

7.3 WHEN a person opens Copilot from a record screen THEN the composer SHALL show a removable context chip naming the record, and the message SHALL carry a `ContextRef` for it. The record screens are: invoice (`features/money-in/InvoiceDetailPage.tsx`), bill (`features/money-out/BillReviewPage.tsx`), party (`features/contacts/PartyRecordPage.tsx`), item (`features/items/ItemsPage.tsx` item dialog and `features/inventory/InventoryItemPage.tsx`), bank line (`features/banking/BankMatchPage.tsx`, `?session&line`), and GST return period (`features/tax/GstReturnPanel.tsx`). A Done for you or Needs you row SHALL open Copilot with an `ai_action` reference.

7.4 WHEN a run starts with context refs THEN the server SHALL validate each ref of a resolvable kind {`invoice`, `bill`, `party`, `item`, `bank_line`, `gst_return`, `ai_action`} before any run row exists: at most 3 resolvable refs, the id well formed, and the record visible to the caller in the active workspace with the scope its domain needs; an `ai_action` ref SHALL also pass the activity log's visibility rule (6.4). A resolvable-kind ref that fails SHALL be refused with "context not found", as attachments are today. Refs of any other kind SHALL stay audit-only as on `main` (stored, bounded by the existing 32-item and 32 KiB caps, `runner.rs:64-65`), never resolved and never shown to the model.

7.5 The server SHALL resolve each valid ref into a short quoted data block (`prompt::data_block`, prompt.rs:91) in the user-role context turn, never in the system string, capped at 4 KiB per record and 8 KiB per message, and labelled as untrusted record data. Bank account numbers and bank-detail vault contents SHALL never be included. A ref the caller lacks scope for at run time (a recovered run) SHALL render as a status line, not data. The `ContextRef` doc comment that says refs are not resolved (types.rs:197-203) SHALL be updated when this lands.

7.6 Context SHALL be read-only grounding. It SHALL NOT pre-fill a write, select a tool, or change the run's profile or mode; any write still goes through the gate.

7.7 "Add document" SHALL stop being a filled button in the shell header (`app/AppShell.tsx:376-386`). Adding a document SHALL be an item in the Copilot composer's add menu ("Add a document"): the file is stored and registered exactly as `features/money-out/UploadPage.tsx:55-84` does, then handed to Copilot. WHEN the workspace has an active document trigger (ai-operator 2c-5) THEN the composer SHALL NOT also start a chat run for the same document; it SHALL say the document is with Copilot and will appear in Needs you. Otherwise it SHALL start an Act-mode chat run with the document attached under the payables profile, whose writes park as proposals as today.

7.8 The manual upload page SHALL stay reachable from Documents and from the composer's add menu ("Review it myself").

7.9 Empty states on Home SHALL be one sentence and one action, the action being to hand something to Copilot. (Amended 2026-12-01 at the owner's request: Home's empty sections are one sentence with no button of their own. The page's actions are the suggested row above it, chosen from loaded data and the person's habits, as `.kiro/specs/adaptive-actions/design.md` describes. This also replaces "one action" in 10.2 for Home.)

## 8. In-app notifications (B7)

8.1 The shell SHALL show a notifications control with the number of Needs you items that arrived since the person last looked, as a number in text (not a dot alone), announced politely to assistive technology when it changes.

8.2 Opening it SHALL list the newest Needs you items (each opening its row or record) and SHALL mark them seen by moving the person's seen-through time forward to the newest listed item's time, never past the server's current time. The seen-through time SHALL never move backwards and is per person per workspace.

8.3 The count SHALL refresh when the window regains focus and at most once a minute while visible. No email, push or SMS notification SHALL be sent in this phase.

8.4 Seen state SHALL NOT resolve or hide any item: Needs you remains the source of truth until the item is decided.

8.5 An AI-originated call or a non-User principal SHALL NOT mark anything seen.

## 9. Mobile parity (apps/mobile, packages/ui-native)

9.1 `packages/design-tokens` native themes (`src/themes.ts`, violet accent today at :58-60 and :86-88) SHALL move to the shared specification's palette (warm neutrals, terracotta accent, danger and success only), light and dark, so native screens match the web before the AI-first surface ships on mobile (ADR-0012 item 3).

9.2 The mobile Home tab (`screens/home/HomeScreen.tsx`) SHALL show Done for you, Needs you and Coming up from the same reads as the web, with Undo, Correct and "Looks right" on Done for you items.

9.3 The mobile Tasks tab (`screens/tasks/TasksScreen.tsx`) SHALL show the full Needs you list from the same read, with the same inline decisions (and the same Reject-only treatment of held AI approvals, 2.9), and its tab SHALL carry the unseen count as a native badge with an accessible label.

9.4 The mobile record screens for the resolvable kinds SHALL offer "Ask Copilot" that opens the Ask tab with the record as context: invoice detail (`app/(app)/money/invoices/[headerId]/index.tsx`, `screens/money/InvoiceDetailScreen.tsx`), bill detail (`app/(app)/money/bills/[id]/index.tsx`, `screens/money-out/BillReviewScreen.tsx`, id is the `ap_bills.bill_id` as on web), stock item (`app/(app)/inventory/items/[id].tsx`), bank match (`app/(app)/banking/match.tsx`), and a customer or vendor opened in `screens/contacts/ContactsScreen.tsx`. Proposals SHALL render the readable change, never raw JSON.

9.5 Mobile SHALL gain an AI settings screen and an AI activity screen, reachable from the Ask tab header and from the Menu. AI settings SHALL offer what the web screen offers: the autonomy section (a person who may manage policy chooses a preset and cap, confirms, and sends the revision they were looking at; anyone else, and any Custom set, per 5.4 and 5.5), the models, the person's private notes with Forget, and the tool count. (Amended 8 December 2026 by [native-mobile](../native-mobile/requirements.md) 2.5; this replaces "autonomy read-only, changing the preset is web-only in this phase".)

## 10. Cross-cutting quality

10.1 Every new read and command SHALL be registered in `apps/core/src/api/v2/ops.rs`, appear in the capabilities report (`api/v2/meta.rs`), have a row in `finance/copilot/reach/decisions.rs` (none offered to a model), sort correctly in `finance/commands/authority.rs`, and be typed in `packages/api-client`.

10.2 Every list and panel SHALL implement loading (skeleton matching the layout), empty (one sentence and one action), error (inline, specific, with retry) and permission states, and SHALL be usable by keyboard with visible focus.

10.3 Status words SHALL always accompany any colour or icon ("Needs you", "Held", "Done on its own", "Undone", "Overdue").

10.4 Screens built or rebuilt here SHALL pass the token check (`rg -n '#[0-9a-fA-F]{3,8}\b|-\[(#|\d)[^\]]*\]' src --glob '!*.css'` returns nothing for the touched files) and SHALL be captured at 375px and 1280px in light and dark, reviewed against the DESIGN.md checklist and the shared visual references, before the slice is called done.

10.5 The end-to-end scenario of the roadmap ("upload a supplier bill with no chat message; under Routine on its own it posts and appears in Done for you; a bill over the cap appears in Needs you") SHALL be run in the browser against a local stack once its Phase 2 prerequisites are on `main` (2c-5, 2c-11, design-2b T16, and an owner-approved preset that can allow a draft or bill). Until then the same flow SHALL be proven on the journal path under "Routine on its own" through a container test and a browser run: an under-cap tool-invoked journal posts and appears in Done for you and Undo reverses it; an over-cap one appears in Needs you as a held AI approval with Reject and "Ask Copilot to do it", and is not approvable there.

10.6 Lint at zero warnings, typecheck, Prettier, the web and mobile unit suites, the Rust default suite, the container suite via `scripts/run-suite-counted.py`, and both clippy invocations SHALL pass for each slice.

## Non-goals and anti-goals

- No new AI write path, no inline ALLOW from chat, no preset that allows drafts or disputes, no change to floor rules or the excluded set other than adding the new person-only operations to it.
- No second review queue or release executor: shared review of held AI writes waits for design-2b T16.
- No routing of the four ungated mutation tools through the gate in this phase (they are made visible, 6.6).
- No custom policy editor; no email, push or SMS; no tax filing calendar (Phase 5e); no tax-aware journal reversal.
- An AI path or a service principal must never undo, acknowledge, mark seen, reject a suggestion, or change autonomy on a person's behalf.
