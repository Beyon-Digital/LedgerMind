# App feature map: what a person can do, which API backs it, and whether the agent can do it

Audit date: 2 December 2026, branch `feat/ui-refresh-adaptive-copilot`. Read-only audit of `apps/web`, `apps/mobile`, `apps/admin`, `packages/api-client` and `apps/core`. Every command op and read path named here is checked against the code by `python3 scripts/app-features-check.py`.

## 1. Legend and counts

| Term | Meaning |
|---|---|
| Feature | One distinct user action or view (a row), numbered `AREA-n` |
| `GET reads/d/n` | A REST read, `GET /api/v2/finance/reads/<domain>/<name>` |
| `POST op` | A REST command, `POST /api/v2/finance/commands/<op>` |
| Other endpoint | Anything that is not a finance read or command (`/api/v1/*`, `/api/v2/finance/identity/*`, `/auth/*`, `/api/v2/admin/*`) is written out in full |
| `app_read d.n` | The agent reads it through the generic `app_read` tool (read name `<domain>.<name>`); `app_reads` lists them, `build_report` charts or tabulates them |
| `†` | The REST read exists but is NOT in the `app_read` registry. None today: the generator also scans the hand-written read files (`readmodels.rs`, `tax.rs` with its `prepare` step, `activity.rs`, `autonomy.rs`, `needs_you.rs`, `inbox.rs`, `extraction.rs`) and one read is hand-wired in `copilot/read_registry_extra.rs` (`commercial.preview_party_import`, a POST that carries rows in its body) |
| `‡` | The read is in the generated table but on the agent denylist (`DENIED` in `copilot/read_registry.rs`): it carries secrets, bank details, raw documents or tool plumbing |
| tool name | An agent tool that exists today: a reach tool (`party.create`, `ar.draft_invoice`, ...; chat runs only), an `sme.*` read or preview, a ledger/tax/media tool, or a web tool |
| `(preview)` | An `sme.preview_*` tool: it stages an approval-bound proposal, never executes |
| none: `op` DECISION | No agent tool. DECISION is the row in `reach/catalog.txt`: OFFER (offered today), ALWAYS (eligible, a person approves every call; needs an ADR-0011 amendment and a hand-written tool), PLANNED (eligible for a later slice), FLOOR (a person only), EXCLUDE (never offered), NOT_FOR_MODEL (worker or event), GATE_NATIVE (`journal.post`, governed by its own gate) |
| PERSON-ONLY by design | Approvals, policy and autonomy edits, payment release, filing a return, secrets and payment destinations, an AI's own review or undo, invites and roles |
| UNGATED | A legacy mutation tool whose dispatch bypasses the governed gate (`UNGATED_MUTATION_TOOLS` in `copilot/tools.rs`) |
| Mobile | Rows say `web` or `web + mobile` under "Where in the UI" |

MCP (`apps/core/src/mcp.rs`) mirrors `tool_specs()`: it sees the ledger, tax, media, `sme.*`, `app_read*`, `build_report` and web tools, but NOT the 11 reach tools, which exist only inside a chat run that carries a server-side binding. So every "tool name" below is reachable from chat, and only the non-reach ones from MCP and REST `tools/invoke`.

| Count | Value |
|---|---|
| Product areas | 30 |
| Feature rows | 277 (239 with a screen; 38 describe API-only capability with no screen) |
| Command ops (mounted `POST /commands/<op>`) | 338 (321 in `ops.rs` + 17 mounted outside it) |
| Ops by decision | ALWAYS 161, EXCLUDE 125, PLANNED 39, OFFER 10, GATE_NATIVE 1, FLOOR 1, NOT_FOR_MODEL 1 |
| Ops the agent can stage today (reach, `sme.*` preview or gate-native) | 15 |
| REST reads (`GET /reads/<domain>/<name>`) | 316 |
| Reads callable through `app_read` | 304 of 316; 12 (‡) denied as secret-bearing or plumbing; 0 (†) not in the registry |
| Reads any web, mobile or api-client code calls | 165; 151 have no screen (agent-only value) |
| Agent tools in `tool_specs()` (MCP and REST) | 50: ledger 7, tax 16, media 5, app 3 (`app_reads`, `app_read`, `build_report`), web 5, `sme.*` 14 |
| Reach tools (chat only) | 11 |

## 2. Findings that change the plan

1. **The `app_read` registry now serves every REST read except the 12 on the denylist (‡).** The 24 reads it used to miss are served: the generator now also scans `readmodels.rs`, `activity.rs`, `autonomy.rs`, `inbox.rs`, `needs_you.rs`, `extraction.rs` and `tax.rs` (including the `prepare` step of its `read_tx_prepared` reads, and the hyphenated name `tax.gst-draft`), and `commercial.preview_party_import`, a POST that carries rows in its body, is hand-wired in `copilot/read_registry_extra.rs`. So Copilot can now see what waits for the person (`workflow.needs_you`, `workflow.inbox_state`), what it did on its own (`copilot.done_for_you`, `copilot.ai_activity`), dated items ahead (`reporting.coming_up`), the autonomy preset, journals and fiscal periods and years, and every `tax.*` read.
2. **Four legacy mutation tools bypass the policy gate** (`create_tax_code`, `deactivate_tax_code`, `enable_tax_pack`, `delete_media`). The catalog says `tax.registration.enable` is EXCLUDE and tax-profile writes are EXCLUDE, yet `enable_tax_pack` does the same work with only a `TOOL_INVOKED` row. `delete_media` deletes a document and no screen can.
3. **Whole domains have write ops and no screen at all**: Projects (42 ops), Assets (13), Revenue (10), FX (8), Treasury writes (7), Consolidation writes (12), Intercompany (7), Simulation (4), Controls (4), Extensions (5), PSP (9), Migration (14), Corrections (5). None has an agent tool either (each is ALWAYS, PLANNED or EXCLUDE), so today only a direct API caller can run them.
4. **No way to send an invoice.** `document_delivery.dispatch` and `.requeue` exist; the UI only prints. Same for reminders and statements.
5. **Agent-only capabilities**: `ar.dispute_item` (no dispute screen), `memory.remember`, `web_search`, `exchange_rate`, `app_read`, `build_report`, `delete_media`.
6. **Client wrappers with no caller**: `redactEvidence`, `verifyEvidenceLink`, `resolveClaimDuplicate`, `recordExtraction` (web and mobile). Their ops (`evidence.redact`, `evidence.verify_link`, `expenses.claim.resolve_duplicate`, `extraction.record`) have no screen.
7. **Settings gaps**: workspace preferences (currency, country, financial-year start, business type) are `GET/PUT /api/v1/preferences` only, so the agent can neither read nor propose them; there are no notification settings anywhere; document series and units have no screen (units are a free-text item code); policy sets and approval rules are API-only (presets only in the UI).
8. **Floor drift**: `is_floor_operation` reserves `tax.return.*.mark_filed` (and `.file`, `.filed`, `.submit`), but no such command is mounted and the GST screen only saves a working-paper draft.
9. **Stale comment**: `apps/web/src/lib/preferences.ts` says "There is no membership-write API"; `api/v2/suite/members.rs` mounts role change and removal and `TeamPanel` uses them.

## 3. Feature map by product area

Columns: Feature | Where in the UI (route / screen) | What the person does | API | Agent today | Gap / decision.

### Home

Route `/app/home`, plus the app shell (notifications, search, suggested actions) that wraps every screen.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **HOME-1** Books at a glance | `/app/home` Your books (web + mobile) | Reads total assets, what customers owe, what is owed to suppliers and net income, each linking onward | GET `reads/reporting/overview`; GET `reads/context/get_entity_profile` | `app_read` `reporting.overview`, `context.get_entity_profile`; `balance_sheet`, `income_statement` | Agent can quote the same figures; `trial_balance`/`balance_sheet`/`income_statement` give the full statements. |
| **HOME-2** Recent postings | `/app/home` Recent activity (web + mobile) | Scans the latest journal postings and opens one | GET `reads/reporting/overview` | `app_read` `reporting.overview` | Same read as HOME-1 (activity rows). |
| **HOME-3** Needs you preview | `/app/home` Needs you (web + mobile) | Sees how many items wait for a decision and jumps to Tasks | GET `reads/workflow/needs_you` | `app_read` `workflow.needs_you` |  |
| **HOME-4** Done for you (what Copilot did) | `/app/home` Done for you (web + mobile) | Reads what Copilot changed on its own, with the outcome of each | GET `reads/copilot/done_for_you` | `app_read` `copilot.done_for_you` | Agent can read the log; it cannot acknowledge or undo it. |
| **HOME-5** Undo an AI change | `/app/home` Undo dialog (also AI activity) (web + mobile) | Reverses one autonomous AI change as a recorded compensating entry, on a chosen date | POST `agent.activity.undo` | none: `agent.activity.undo` EXCLUDE | A model must never undo its own work. PERSON-ONLY by design (`agent.activity.undo`) |
| **HOME-6** Mark an AI change "Looks right" | `/app/home` Done for you (web + mobile) | Acknowledges that a change was reviewed | POST `agent.activity.acknowledge` | none: `agent.activity.acknowledge` EXCLUDE | PERSON-ONLY by design (`agent.activity.acknowledge`) |
| **HOME-7** Correct an AI change by asking Copilot | `/app/home` Done for you; `/app/ask/activity` (web + mobile) | Opens Copilot with the AI action in context | none (UI-only) | n/a (destination is the agent) |  |
| **HOME-8** Coming up | `/app/home` Coming up (web + mobile) | Sees bills due, invoices overdue and similar dated items, then opens one or asks Copilot | GET `reads/reporting/coming_up` | `app_read` `reporting.coming_up` |  |
| **HOME-9** Suggested actions strip | Above every screen (not chat) (web) | Taps the few actions that fit the data and the person's habits; the rest under More | none (UI-only) | none (UI-only; local habit store) | Preferences live in browser storage, not the workspace. |
| **HOME-10** Notifications bell | Shell top bar (web + mobile) | Sees the count of new Needs-you items; opening it marks them seen | GET `reads/workflow/inbox_state`; POST `workflow.inbox.mark_seen` | none: `workflow.inbox.mark_seen` NOT_FOR_MODEL; `app_read` `workflow.inbox_state` | Internal cursor; no reason for a model to touch it. `workflow.inbox.mark_seen`: A person's own seen cursor; person-only, and an AI-originated call is refused by prefix. |
| **HOME-11** Search pages and chats | Shell, Ctrl+K (web) | Jumps to a page or an earlier chat by name | none (UI-only) | none (UI-only, client-side) | `app_screens` lets the agent find screens by words. |
| **HOME-12** Appearance (light / dark / system) | Shell Settings menu; Settings page (web) | Switches the colour mode | none (UI-only) | none (UI-only, browser storage) | Per-device, not a workspace setting. |

### Tasks / Needs you

Route `/app/tasks`. The server decides what waits for a person (`workflow/needs_you`) and names the deciding path for each row.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **TASK-1** Needs-you list | `/app/tasks` (web + mobile) | Pages through approvals, work items, chat proposals and AI suggestions waiting on the person | GET `reads/workflow/needs_you` | `app_read` `workflow.needs_you` |  |
| **TASK-2** Approve or reject an approval row | `/app/tasks` row; AI proposals (web + mobile) | Decides a workflow approval (payment, bill, journal, policy-held write) | POST `workflow.approval.decide` | none: `workflow.approval.decide` EXCLUDE | No self-approval: ADR-0011 item 5. PERSON-ONLY by design (`workflow.approval.decide`) |
| **TASK-3** Approve or reject a bill row | `/app/tasks` row (web + mobile) | Decides a submitted supplier bill from the list | POST `payables.bill.decide` | none: `payables.bill.decide` EXCLUDE | PERSON-ONLY by design (`payables.bill.decide`) |
| **TASK-4** Approve or reject a chat proposal | `/app/tasks` row; `/app/ask/proposal` (web + mobile) | Approves (runs) or rejects a change Copilot staged in chat | POST `/api/v1/copilot/proposals/{id}/approve\|reject` | none (the person is the approver; the proposal is the gate's own artifact) | PERSON-ONLY by design. |
| **TASK-5** Accept an AI suggestion | `/app/tasks` row (web + mobile) | Accepts a suggested journal through the Command Gate | POST `/api/v1/copilot/suggestions/{id}/accept` | none (the suggestion is the agent's output; accept is the person's click) | PERSON-ONLY by design. |
| **TASK-6** Pass on an AI suggestion | `/app/tasks` row (web + mobile) | Rejects a suggestion | POST `agent.suggestion.reject` | none: `agent.suggestion.reject` EXCLUDE | PERSON-ONLY by design (`agent.suggestion.reject`) |
| **TASK-7** Open the record behind a row / Ask Copilot about it | `/app/tasks` row (web + mobile) | Opens the bill, payment, document, journal or chat the row is about | none (UI-only) | n/a (navigation) |  |
| **TASK-8** Hand Copilot a document (empty state) | `/app/tasks`, `/app/home` (web + mobile) | Starts a Copilot chat with a file attached | none (UI-only) | n/a (navigation) |  |

### Money in

Routes under `/app/money` for customers: the Money hub, receivables, invoices, receipts and corrections.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **IN-1** Money hub totals | `/app/money` (web + mobile) | Sees assets, receivables and payables at a glance; shortcuts New bill / New invoice | GET `reads/reporting/money_snapshot`; GET `reads/reporting/overview` | `app_read` `reporting.money_snapshot`, `reporting.overview` |  |
| **IN-2** Receivables list (who owes you) | `/app/money/incoming` (web + mobile) | Lists open invoices with ageing and state; opens one or records a receipt | GET `reads/reporting/ar_aging`; GET `reads/receivables/list_open_items`; GET `reads/reporting/money_snapshot` | `app_read` `reporting.ar_aging`, `receivables.list_open_items`, `reporting.money_snapshot`; `sme.ar_aging`, `sme.open_items` |  |
| **IN-3** Draft invoices list | `/app/money/incoming` Drafts (web + mobile) | Lists unissued drafts and opens one | GET `reads/commercial/list_headers` | `app_read` `commercial.list_headers` |  |
| **IN-4** Discard a draft invoice | `/app/money/incoming` Drafts; review page (web + mobile) | Permanently deletes a draft | POST `commercial.document.discard` | none: `commercial.document.discard` ALWAYS | `commercial.document.discard`: Drafts are non-posting, but the delete is physical (lines, taxes, header) with no tombstone... |
| **IN-5** New invoice (draft) | `/app/money/invoices/new` (web + mobile) | Picks a customer and items, enters lines, due date and memo; saves a draft | POST `commercial.document.draft`; GET `reads/commercial/list_contacts`; GET `reads/commercial/search_parties`; GET `reads/commercial/list_catalog_items`; GET `reads/commercial/preview_totals` | `ar.draft_invoice, ap.draft_bill`; `app_read` `commercial.list_contacts`, `commercial.search_parties`, `commercial.list_catalog_items`, `commercial.preview_totals` | Agent drafts only; a person reviews and issues. |
| **IN-6** Edit a draft invoice | `/app/money/invoices/:id/edit` (web + mobile) | Changes customer, lines, dates and memo on a draft | POST `commercial.document.update`; GET `reads/commercial/get_header`; GET `reads/commercial/list_lines` | none: `commercial.document.update` PLANNED; `app_read` `commercial.get_header`, `commercial.list_lines` | Needs an update/undo path: activity undo covers creation only. `commercial.document.update`: Draft-only, non-posting, overwritable by another update... |
| **IN-7** Add a customer inline | New-invoice customer picker (web + mobile) | Creates a customer without leaving the invoice | POST `commercial.party.create` | `party.create` |  |
| **IN-8** Choose line tax, tax date, place of supply | Invoice and bill drafts (line tax card) (web + mobile) | Changes the tax code, tax date or place of supply of a line, with a reason; reprices | POST `commercial.document.update`; GET `reads/commercial/preview_totals` | none: `commercial.document.update` PLANNED; `app_read` `commercial.preview_totals`; `resolve_tax`, `compute_tax` | Same blocker as IN-6; the tax resolver itself is readable (`resolve_tax`, `compute_tax`). `commercial.document.update`: Draft-only, non-posting, overwritable by another update... |
| **IN-9** Review and issue an invoice | `/app/money/invoices/:id/review` (web + mobile) | Checks totals and tax, then issues: posts the journal and burns the legal number | POST `commercial.document.issue`; GET `reads/commercial/get_header`; GET `reads/commercial/list_lines`; GET `reads/commercial/preview_totals` | none: `commercial.document.issue` ALWAYS; `app_read` `commercial.get_header`, `commercial.list_lines`, `commercial.preview_totals` | Best next tool: needs the draft id from `ar.draft_invoice`. `commercial.document.issue`: Compensable (void or credit note) but customer-binding and tax-relevant: it burns a gap-free... |
| **IN-10** Invoice detail | `/app/money/invoices/:id` (web + mobile) | Sees status, lines, payments received, the due schedule and promised dates | GET `reads/commercial/get_header`; GET `reads/commercial/list_lines`; GET `reads/receivables/get_open_item_by_header`; GET `reads/receivables/list_allocations_for_item`; GET `reads/receivables/get_schedule` | `app_read` `commercial.get_header`, `commercial.list_lines`, `receivables.get_open_item_by_header`, `receivables.list_allocations_for_item`, `receivables.get_schedule`; `sme.document_status` |  |
| **IN-11** Invoice issued confirmation | `/app/money/invoices/:id/issued` (web + mobile) | Confirms the issue and offers View / Record payment | GET `reads/commercial/get_header`; GET `reads/receivables/get_open_item_by_header` | `app_read` `commercial.get_header`, `receivables.get_open_item_by_header` |  |
| **IN-12** Print an invoice | Invoice detail (web) | Prints through the browser | none (UI-only) | none (UI-only) |  |
| **IN-13** Record a receipt | `/app/money/receipts/new[/:openItemId]` (web + mobile) | Records money received against an open invoice into a bank account | POST `payments.receipt.record`; GET `reads/receivables/list_open_items`; GET `reads/core/search_accounts` | `sme.preview_record_receipt` (preview); `app_read` `receivables.list_open_items`, `core.search_accounts` | Agent previews only; the approval binds the residual diff. |
| **IN-14** Receipt recorded confirmation | `/app/money/receipts/:settlementId` (web + mobile) | Reads the settlement and what it was applied to; Match bank transfer link | GET `reads/receivables/get_settlement`; GET `reads/settlements/get_payment_by_settlement`; GET `reads/receivables/list_allocations_for_item` | `app_read` `receivables.get_settlement`, `settlements.get_payment_by_settlement`, `receivables.list_allocations_for_item` |  |
| **IN-15** Reverse a receipt | Invoice detail > Payments received (web) | Reverses a recorded receipt with a reason and date | POST `corrections.payment.reverse`; GET `reads/settlements/get_payment`; GET `reads/settlements/get_payment_by_settlement` | none: `corrections.payment.reverse` ALWAYS; `app_read` `settlements.get_payment`, `settlements.get_payment_by_settlement` | `corrections.payment.reverse`: Terminal by design (already_terminal, linked refunds and chargebacks cannot be reversed)... |
| **IN-16** Void an invoice | Invoice detail > Change this invoice (web) | Voids an issued invoice (irreversible posting) | POST `commercial.document.void` | none: `commercial.document.void` ALWAYS | `commercial.document.void`: The code itself calls void an irreversible posting op... |
| **IN-17** Issue a credit note | Invoice detail > Change this invoice (web) | Corrects an issued invoice with a credit note bound to its observed version | POST `commercial.document.correct` | `sme.preview_correct_document` (preview) |  |
| **IN-18** Cancel and replace an invoice | Invoice detail > Change this invoice (web) | Voids and re-issues in one step | POST `commercial.document.cancel_replace` | none: `commercial.document.cancel_replace` ALWAYS | `commercial.document.cancel_replace`: Composes a void (irreversible, reverses standing allocations and absorbs the residual) with a... |
| **IN-19** Dispute an open invoice | No screen (UI shows only the dispute state and promised date) | Agent-only: marks an open receivable as disputed with a reason | POST `receivables.open_item.dispute` | `ar.dispute_item` | Capability the agent has and no screen offers; the UI reads the result. |
| **IN-20** Customer statement and ageing reports | `/app/tools/reports` (web) | See REP-4 and REP-6 | none (UI-only) | see Reports |  |
| **IN-21** Send an invoice to the customer | No screen (the UI only prints, IN-12) | Not available in the UI | POST `document_delivery.dispatch`; POST `document_delivery.requeue` | none: `document_delivery.dispatch` ALWAYS, `document_delivery.requeue` ALWAYS | Gap: no way to email or re-send an invoice or reminder from anywhere. `document_delivery.dispatch`: Sends to an outside party and cannot be recalled... `document_delivery.requeue`: A retry of an external email under the same snapshot and provider key... |

### Money out

Routes under `/app/money` for suppliers: bills, drafts, duplicates and approval.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **OUT-1** Bills list | `/app/money/bills` (also `/outgoing`) (web + mobile) | Lists registered bills, filtered by status; opens one | GET `reads/payables/list_bills` | `app_read` `payables.list_bills`; `sme.bill_status`, `sme.ap_aging` |  |
| **OUT-2** Enter a bill by hand | `/app/money/bills/new` (web + mobile) | Picks a vendor, enters invoice number, date, lines, expense account, due date; registers the bill | POST `commercial.document.draft`; POST `payables.bill.register`; GET `reads/commercial/list_contacts`; GET `reads/core/search_accounts`; GET `reads/commercial/preview_totals` | `ar.draft_invoice, ap.draft_bill`; `payables.register_bill`; `app_read` `commercial.list_contacts`, `core.search_accounts`, `commercial.preview_totals` | Agent drafts and registers; registration is non-posting and always held for a person. |
| **OUT-3** Bill from a purchase order | `/app/money/bills/new?order=...` (web) | Starts a bill pre-filled from an open PO | POST `payables.bill.register`; GET `reads/procurement/list_pos`; GET `reads/procurement/list_po_lines` | `payables.register_bill`; `app_read` `procurement.list_pos`, `procurement.list_po_lines` |  |
| **OUT-4** Add a vendor inline | Bill entry vendor picker (web + mobile) | Creates a vendor without leaving the bill | POST `commercial.party.create` | `party.create` |  |
| **OUT-5** Bill review | `/app/money/bills/:id` (web + mobile) | Sees bill state, lines, events, payable item, schedule and PO match | GET `reads/payables/get_bill`; GET `reads/payables/list_bill_events`; GET `reads/payables/get_open_item`; GET `reads/payables/get_schedule`; GET `reads/commercial/get_header` | `app_read` `payables.get_bill`, `payables.list_bill_events`, `payables.get_open_item`, `payables.get_schedule`, `commercial.get_header`; `sme.bill_status` |  |
| **OUT-6** Submit a bill for approval | Bill review (web + mobile) | Sends a registered bill into the approval queue | POST `payables.bill.submit` | `payables.submit_bill` (needs an approval) | Best next tool: needs the bill id from `payables.register_bill`. `payables.bill.submit`: Requests an approval, executes nothing financial... |
| **OUT-7** Approve or reject a bill | Bill review; Tasks (web + mobile) | An approver decides the bill | POST `payables.bill.decide` | none: `payables.bill.decide` EXCLUDE | PERSON-ONLY by design (`payables.bill.decide`) |
| **OUT-8** Post an approved bill | Bill review (web + mobile) | Posts the journal and creates the liability | POST `payables.bill.post` | none: `payables.bill.post` ALWAYS | `payables.bill.post`: Posts a journal and creates a liability. It only runs on an APPROVED bill whose approval was... |
| **OUT-9** Cancel a bill | Bill review (web + mobile) | Terminally cancels a bill | POST `payables.bill.cancel` | none: `payables.bill.cancel` ALWAYS | `payables.bill.cancel`: Terminal: no un-cancel command exists, and re-registering the same header just converges onto... |
| **OUT-10** Review possible duplicates | `/app/money/bills/:id/duplicate` (web + mobile) | Compares look-alikes and decides: duplicate or legitimate | GET `reads/payables/list_duplicate_candidates`; POST `payables.bill.resolve_duplicate` | none: `payables.bill.resolve_duplicate` EXCLUDE; `app_read` `payables.list_duplicate_candidates` | `payables.bill.resolve_duplicate`: A review decision that overrides a system control (LEGITIMATE lets a flagged bill continue to... |
| **OUT-11** Bill approved confirmation | `/app/money/bills/:id/approved` (web + mobile) | Sees the approved bill and its payment schedule; Go to payments | GET `reads/payables/get_bill`; GET `reads/payables/get_schedule` | `app_read` `payables.get_bill`, `payables.get_schedule` |  |
| **OUT-12** Bill open-item handling: hold, release, close, write off, reverse an allocation | No screen | Not available in the UI | POST `payables.open_item.hold`; POST `payables.open_item.release_hold`; POST `payables.open_item.close`; POST `payables.open_item.write_off`; POST `payables.open_item.materialize`; POST `payables.allocation.reverse` | `payables.hold_payment` (needs an approval), `payables.open_item.release_hold` ALWAYS, `payables.open_item.close` ALWAYS, `payables.open_item.write_off` ALWAYS, `payables.open_item.materialize` EXCLUDE, `payables.allocation.reverse` ALWAYS | `hold` is a protective brake and a good early tool. `payables.open_item.hold`: A protective brake that only blocks payment and creates a WorkItem. No ledger or money effect... `payables.open_item.release_hold`: Removing a hold (possibly set by a person for fraud or dispute review) relaxes a control and... +4 more op reasons in Appendix A |

### Documents / evidence

Routes `/app/money/documents/new`, `/app/money/documents/:id`, `/app/money/evidence[/:id]`. Files go through `/api/v1/media`; the vault records are `evidence.*`.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **DOC-1** Add a document (upload) | `/app/money/documents/new`; Copilot composer (web + mobile) | Uploads a bill, receipt or statement; registers it in the vault and extracts details | POST `/api/v1/media`; POST `evidence.register`; POST `evidence.extract` | none: `evidence.register` ALWAYS, `evidence.extract` PLANNED; `list_media`, `get_media`, `extract_document_text` (read only); upload by `media_upload_url` (ungated) | Agent cannot register or extract into the vault. `evidence.register`: The locator is proven only when source_media_object_id is given. Otherwise bucket, key and check... `evidence.extract`: Produces only an extraction-run record that still needs human review... |
| **DOC-2** Browse documents (vault) | `/app/money/evidence` (web + mobile) | Pages through recorded evidence objects and media | GET `reads/evidence/list_objects`; GET `/api/v1/media`, `/api/v1/media/stats` | `app_read` `evidence.list_objects`; `list_media` |  |
| **DOC-3** Check extracted details | `/app/money/documents/:id` (web + mobile) | Reviews OCR/AI extraction, edits fields, extracts again | GET `reads/evidence/get_object`; GET `reads/evidence/list_extraction_runs`; GET `reads/evidence/get_extraction_run`; GET `reads/evidence/extraction_status`; POST `extraction.review`; POST `/api/v1/media/{id}/extract` | none: `extraction.review` EXCLUDE; `app_read` `evidence.get_object`, `evidence.list_extraction_runs`, `evidence.get_extraction_run`, `evidence.extraction_status`; `extract_document_text` | PERSON-ONLY by design (`extraction.review`) |
| **DOC-4** Confirm details and register the bill | `/app/money/documents/:id` (web + mobile) | Turns reviewed fields into a registered bill | POST `payables.bill.register`; POST `commercial.document.draft` | `payables.register_bill`; `ar.draft_invoice, ap.draft_bill` |  |
| **DOC-5** View the original file | Document review; evidence detail (web + mobile) | Downloads or previews the source PDF/image | GET `/api/v1/media/{id}/download` | `get_media` |  |
| **DOC-6** Evidence detail (versions, extraction runs, custody) | `/app/money/evidence/:id` (web + mobile) | Follows an object: versions, extraction history, who handled it | GET `reads/evidence/get_object`; GET `reads/evidence/list_versions`; GET `reads/evidence/list_extraction_runs` | `app_read` `evidence.get_object`, `evidence.list_versions`, `evidence.list_extraction_runs` |  |
| **DOC-7** Place or release a legal hold | `/app/money/evidence/:id` (web + mobile) | Freezes an object against change | POST `evidence.set_hold` | none: `evidence.set_hold` ALWAYS | `evidence.set_hold`: Setting a hold is protective, but clearing it makes redaction possible... |
| **DOC-8** Review a bank-statement document | Document review (statement type) (web + mobile) | Reviews parsed transactions and imports them to a bank account | POST `banking.import.stage`; GET `reads/banking/list_staged_rows` | none: `banking.import.stage` ALWAYS; `app_read` `banking.list_staged_rows` | `banking.import.stage`: It posts no journal, but staging queues a worker job that runs parse then commit, so statement... |
| **DOC-9** Redact, verify a link, append a version, link evidence | No screen (client wrappers `redactEvidence`, `verifyEvidenceLink` have no caller) | Not available in the UI | POST `evidence.redact`; POST `evidence.verify_link`; POST `evidence.append_version`; POST `evidence.link`; POST `extraction.record` | none: `evidence.redact` EXCLUDE, `evidence.verify_link` EXCLUDE, `evidence.append_version` ALWAYS, `evidence.link` ALWAYS, `extraction.record` ALWAYS | API and wrappers exist; no screen exposes them. `evidence.redact`: One-way and trigger-enforced; it cannot be cleared. Held objects refuse, but the same model coul... `evidence.verify_link`: It is an attestation: a model verifying a link it or another model asserted would be... +3 more op reasons in Appendix A |
| **DOC-10** Delete a document | No screen | Not available in the UI | DELETE `/api/v1/media/{id}` | `delete_media` (UNGATED mutation tool) | SURPRISE: the agent can delete documents, no screen can; it bypasses the policy gate (`UNGATED_MUTATION_TOOLS`). |

### Bank

Routes `/app/money/bank`, `/bank/match`, `/bank/matched`. Reconciliation sessions and statement import.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **BANK-1** Bank accounts list | `/app/money/bank` (web + mobile) | Sees accounts with last-import state and documents in the vault | GET `reads/banking/list_accounts`; GET `/api/v1/media/stats` | `app_read` `banking.list_accounts` |  |
| **BANK-2** Open a bank account | `/app/money/bank` Open account (web) | Adds a bank account on a ledger asset account | POST `banking.account.open`; GET `reads/core/search_accounts` | `bank.open_account`; `app_read` `core.search_accounts` |  |
| **BANK-3** Import a statement (CSV / OFX / QIF) | `/app/money/bank` Import statement (web) | Uploads a file, maps columns, checks, commits lines | POST `/api/v1/media`; POST `evidence.register`; POST `banking.import.stage`; POST `banking.import.parse`; POST `banking.import.commit`; GET `reads/banking/list_staged_rows` | none: `evidence.register` ALWAYS, `banking.import.stage` ALWAYS, `banking.import.parse` EXCLUDE, `banking.import.commit` EXCLUDE; `app_read` `banking.list_staged_rows` | Mobile only uploads the file to the vault (no column mapping or commit). `evidence.register`: The locator is proven only when source_media_object_id is given. Otherwise bucket, key and check... `banking.import.stage`: It posts no journal, but staging queues a worker job that runs parse then commit, so statement... +2 more op reasons in Appendix A |
| **BANK-4** See unmatched bank lines | `/app/money/bank` Transaction inbox (web + mobile) | Lists lines still awaiting a match | GET `reads/reconciliation/fetch_session_lines`; GET `reads/reconciliation/fetch_bank_line` | `app_read` `reconciliation.fetch_session_lines`, `reconciliation.fetch_bank_line`; `sme.unmatched_bank_items` |  |
| **BANK-5** Start a matching session | `/app/money/bank` Matching session (web + mobile) | Opens a session for a statement window with opening and closing balances | POST `recon.session.open`; GET `reads/reconciliation/fetch_session` | none: `recon.session.open` ALWAYS; `app_read` `reconciliation.fetch_session` | `recon.session.open`: It asserts statement balances, and they gate close... |
| **BANK-6** Find matches | Matching session (web + mobile) | Generates candidate matches | POST `recon.candidates.generate`; GET `reads/reconciliation/session_matches` | `recon.find_matches` (needs an approval); `app_read` `reconciliation.session_matches` | `recon.candidates.generate`: It writes only proposals and session membership, with no money or ledger effect, and commit... |
| **BANK-7** Match a bank transfer | `/app/money/bank/match` (web + mobile) | Confirms a candidate, then commits it (posts and settles the invoice or bill) | POST `recon.match.confirm`; POST `recon.match.commit`; GET `reads/reconciliation/fetch_match`; GET `reads/reconciliation/match_left_lines` | `sme.preview_confirm_match` (preview); none: `recon.match.commit` ALWAYS; `app_read` `reconciliation.fetch_match`, `reconciliation.match_left_lines` | Agent previews the confirm; commit is held (`ALWAYS`). `recon.match.commit`: It posts journals and settles AR/AP in one transaction... |
| **BANK-8** Reject a proposed match | `/app/money/bank/match` (web + mobile) | Rejects a candidate with a reason | POST `recon.match.reject` | none: `recon.match.reject` PLANNED | `recon.match.reject`: Pre-commit, with no money or ledger effect... |
| **BANK-9** Ignore or park a bank line | `/app/money/bank/match` (web + mobile) | Dispositions a line that is not a match | POST `recon.line.ignore`; POST `recon.line.park` | none: `recon.line.ignore` ALWAYS, `recon.line.park` ALWAYS | `recon.line.ignore`: A trigger allows PENDING to IGNORED but never back, and no un-ignore command exists... `recon.line.park`: It is the safest disposition because a person adjudicates later... |
| **BANK-10** Close a session | Matching session (web + mobile) | Closes once every line is resolved | POST `recon.session.close` | none: `recon.session.close` ALWAYS | `recon.session.close`: Terminal: every other recon command demands an OPEN session, so after close no reverse, ignore... |
| **BANK-11** Transfer matched confirmation | `/app/money/bank/matched` (web + mobile) | Sees the committed match and the linked payment | GET `reads/reconciliation/fetch_match`; GET `reads/settlements/get_payment_by_settlement` | `app_read` `reconciliation.fetch_match`, `settlements.get_payment_by_settlement` |  |
| **BANK-12** Reverse a match; record a bank adjustment | No screen | Not available in the UI | POST `recon.match.reverse`; POST `recon.adjustment.record`; POST `banking.account.update` | none: `recon.match.reverse` ALWAYS, `recon.adjustment.record` ALWAYS, `banking.account.update` ALWAYS | `recon.match.reverse`: It is a compensating command that posts reversal journals and re-opens AR/AP items... `recon.adjustment.record`: It posts a journal for the bank line's full absolute amount against a model-chosen counterpart... +1 more op reasons in Appendix A |

### Payments

Routes `/app/money/payments/*` and `/app/tools/payments`: prepare, approve, release, sent, settled.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **PAY-1** Payments overview | `/app/money/payments`, `/app/tools/payments` (web + mobile) | Sees payables in every stage, from open to settled | GET `reads/payables/list_open_items`; GET `reads/workflow/list_approvals` | `app_read` `payables.list_open_items`, `workflow.list_approvals`; `sme.payment_status`, `sme.open_items` |  |
| **PAY-2** Prepare a payment | `/app/money/payments/prepare` (web + mobile) | Picks a vendor, bills, payee bank account, funding account, value date and connector; submits for approval | POST `payments.prepare`; GET `reads/payables/list_open_items`; GET `reads/commercial/list_contacts`; GET `reads/commercial/list_beneficiaries`; GET `reads/treasury/list_cash_accounts` | none: `payments.prepare` ALWAYS; `app_read` `payables.list_open_items`, `commercial.list_contacts`, `commercial.list_beneficiaries`‡, `treasury.list_cash_accounts` | Moves no money; a good next tool, but the payee list read is denied to the agent (‡). `payments.prepare`: Moves no money and posts nothing, but pins a payee and funding account and puts an approval... |
| **PAY-3** Add payee bank details | Prepare payment > Add bank details (web) | Registers a beneficiary and seals bank details in the vault | POST `commercial.bank_detail.store`; POST `commercial.beneficiary.register` | none: `commercial.bank_detail.store` EXCLUDE, `commercial.beneficiary.register` EXCLUDE | Secrets are never an AI surface. PERSON-ONLY by design (`commercial.bank_detail.store`, `commercial.beneficiary.register`) |
| **PAY-4** Approve a payment | `/app/money/payments/approve` (web + mobile) | An approver reviews payee, amount and expiry and approves or rejects | POST `payments.approve`; GET `reads/workflow/get_approval`; GET `reads/settlements/get_intent` | none: `payments.approve` EXCLUDE; `app_read` `workflow.get_approval`, `settlements.get_intent` | PERSON-ONLY by design (`payments.approve`) |
| **PAY-5** Release a payment | `/app/money/payments/release` (web + mobile) | Releases an approved payment to the bank connector | POST `payments.release`; GET `reads/integrations/get_dispatch_by_intent` | none: `payments.release` FLOOR; `app_read` `integrations.get_dispatch_by_intent` | FLOOR (ADR-0011): a person always releases. PERSON-ONLY by design (`payments.release`) |
| **PAY-6** Track a sent payment | `/app/money/payments/sent` (web + mobile) | Sees provider reference, submissions and the effect | GET `reads/settlements/get_intent`; GET `reads/integrations/get_dispatch_by_intent`; GET `reads/payables/list_allocations_for_settlement` | `app_read` `settlements.get_intent`, `integrations.get_dispatch_by_intent`, `payables.list_allocations_for_settlement` |  |
| **PAY-7** Settled payment | `/app/money/payments/settled` (web + mobile) | Sees the bank-confirmed payment, settlement and journal | GET `reads/settlements/get_payment`; GET `reads/payables/list_allocations_for_settlement` | `app_read` `settlements.get_payment`, `payables.list_allocations_for_settlement` |  |
| **PAY-8** Record a payment made outside the app | No screen (agent preview and API) | Records a vendor payment against bills | POST `payments.payment.record` | `sme.preview_record_payment` (preview) |  |
| **PAY-9** Refunds, chargebacks, allocations, unapplied cash | No screen | Not available in the UI | POST `payments.refund.record`; POST `payments.chargeback.record`; POST `payments.allocation.reverse`; POST `payments.unapplied.apply`; POST `payables.allocation.apply`; POST `receivables.allocation.apply` | none: `payments.refund.record` ALWAYS, `payments.chargeback.record` ALWAYS, `payments.allocation.reverse` ALWAYS, `payments.unapplied.apply` ALWAYS, `payables.allocation.apply` ALWAYS, `receivables.allocation.apply` EXCLUDE | `payments.refund.record`: Books cash out, gated by the original settlement's residual... `payments.chargeback.record`: Money-out record against a customer receipt... +4 more op reasons in Appendix A |
| **PAY-10** Payment-connector (PSP) setup and settlement | No screen (operator and worker) | Not available in the UI | POST `psp.connection.open`; POST `psp.connection.request_activation`; POST `psp.connection.activate`; POST `psp.dispatch.submit`; +5 more ops (Appendix A) | none: 9 ops (ALWAYS 2, EXCLUDE 6, PLANNED 1; Appendix A) | Connectors and settlement landing; releasing money stays FLOOR. `psp.connection.open`: Payment-rail configuration whose payload carries a webhook secret, so a secret would travel... `psp.connection.request_activation`: No model use case. It belongs to the payment-rail setup flow that a person drives end to end. +7 more op reasons in Appendix A |

### Expenses

Routes `/app/tools/expense` (new), `/app/tools/expenses` (list), `/app/tools/expense/:id/submitted`.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **EXP-1** Submit an expense | `/app/tools/expense` (web + mobile) | Enters claimant, report date, reference and lines (category, date, paid by, amount); registers and submits | POST `expenses.claim.register`; POST `expenses.claim.submit`; GET `reads/expenses/active_profile`; GET `reads/expenses/list_rates`; GET `reads/commercial/list_contacts` | `expenses.register_claim`; `expenses.submit_claim` (needs an approval); `app_read` `expenses.active_profile`, `expenses.list_rates`, `commercial.list_contacts` | Agent registers a draft claim; submit is the next step. `expenses.claim.submit`: Creates commercial drafts plus an approval request; no journal... |
| **EXP-2** Add an employee (claimant) | Expense claimant picker (web) | Creates an employee party | POST `commercial.party.create` | `party.create` |  |
| **EXP-3** Claims list | `/app/tools/expenses` (web) | Pages through claims filtered by status and claimant | GET `reads/expenses/list_claims` | `app_read` `expenses.list_claims` |  |
| **EXP-4** Claim detail | `/app/tools/expense/:id/submitted` (web + mobile) | Sees claim, lines and receipts | GET `reads/expenses/get_claim`; GET `reads/expenses/list_lines`; GET `reads/expenses/list_receipts` | `app_read` `expenses.get_claim`, `expenses.list_lines`, `expenses.list_receipts` |  |
| **EXP-5** Approve or reject a claim | Claims list / claim detail (web) | An approver decides | POST `expenses.claim.decide` | none: `expenses.claim.decide` EXCLUDE | PERSON-ONLY by design (`expenses.claim.decide`) |
| **EXP-6** Post a claim | Claims list / claim detail (web) | Posts an approved claim to the books | POST `expenses.claim.post` | none: `expenses.claim.post` ALWAYS | `expenses.claim.post`: Posts journals and creates employee and card payables... |
| **EXP-7** Cancel a claim | Claims list / claim detail (web) | Cancels a claim | POST `expenses.claim.cancel` | none: `expenses.claim.cancel` ALWAYS | `expenses.claim.cancel`: Terminal (no un-cancel) and can discard an approved claim; no ledger effect... |
| **EXP-8** Resolve a duplicate claim; void; sync; card clearing; policy and rates | No screen (wrapper `resolveClaimDuplicate` has no caller) | Not available in the UI | POST `expenses.claim.resolve_duplicate`; POST `expenses.claim.void`; POST `expenses.claim.sync`; POST `expenses.card.clear`; POST `expenses.policy.upsert`; POST `expenses.policy.activate` | none: `expenses.claim.resolve_duplicate` EXCLUDE, `expenses.claim.void` ALWAYS, `expenses.claim.sync` PLANNED, `expenses.card.clear` ALWAYS, `expenses.policy.upsert` EXCLUDE, `expenses.policy.activate` EXCLUDE | `expenses.claim.resolve_duplicate`: Review decision that overrides a duplicate-detection control (and post refuses suspect claims... `expenses.claim.void`: Posts reversal journals and the VOID_ABSORB close cannot be reversed (allocation reversal... +4 more op reasons in Appendix A |

### Accounting & journal

Routes `/app/tools/accounting[/accounts/:number]`, `/app/tools/journal[/:id]`.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **ACC-1** Chart of accounts | `/app/tools/accounting` (web + mobile) | Lists and searches accounts with balances | GET `reads/core/accounts`; GET `reads/core/search_accounts` | `app_read` `core.accounts`, `core.search_accounts`; `list_accounts` |  |
| **ACC-2** New account | `/app/tools/accounting` New account (web + mobile) | Adds an account (number, name, type) | POST `core.accounts.upsert` | none: `core.accounts.upsert` ALWAYS | Chart changes: the upsert silently overwrites an existing number. `core.accounts.upsert`: Accounting configuration. The upsert silently overwrites name and type of an existing number... |
| **ACC-3** Account detail and general ledger | `/app/tools/accounting/accounts/:number` (web + mobile) | Sees one account's entries with running balance; loads more | GET `reads/core/account`; GET `reads/temporal/journal_lines` | `app_read` `core.account`, `temporal.journal_lines`; `get_account`, `general_ledger` |  |
| **ACC-4** Post a manual journal entry | `/app/tools/accounting` Post entry (web + mobile) | Posts a balanced entry with description, value date and debit/credit lines | POST `journal.post` | `submit_journal_entry, post_taxed_entry` | Gate-native: policy-judged and approved like every AI write. |
| **ACC-5** Journal list | `/app/tools/journal` (web + mobile) | Pages through committed journals | GET `reads/core/journals` | `app_read` `core.journals` |  |
| **ACC-6** Journal detail | `/app/tools/journal/:id` (web + mobile) | Sees lines, the posting receipt, the command audit and effects | GET `reads/posting/get_journal`; GET `reads/posting/journal_lines`; GET `reads/commands/get_receipt`; GET `reads/commands/list_audit_for_command`; GET `reads/commands/list_effects` | `app_read` `posting.get_journal`, `posting.journal_lines`, `commands.get_receipt`, `commands.list_audit_for_command`, `commands.list_effects` |  |
| **ACC-7** Reverse a journal | No direct screen (done by AI Undo, HOME-5) | Reverses one posted entry | POST `journal.reverse` | none: `journal.reverse` EXCLUDE | `journal.reverse`: A person's undo, not a model decision; it mirrors one posted journal. Not offered this phase. |
| **ACC-8** Other ledger writes: adjustments, batches, secondary books, books map | No screen | Not available in the UI | POST `books.adjustment.post`; POST `books.batch.post`; POST `books.initialize`; POST `books.secondary.create`; +3 more ops (Appendix A) | none: 7 ops (ALWAYS 5, EXCLUDE 2; Appendix A) | `books.adjustment.post`: Ledger write outside the one approval-bound path the gate supports (grounding::execute only... `books.batch.post`: Posts to the primary ledger as a synthetic journal.post with claim_id None and approval_id... +5 more op reasons in Appendix A |

### Reports

Route `/app/tools/reports`: one screen, eight reports, a period control, Print and Export CSV.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **REP-1** Income statement | `/app/tools/reports` Report (web + mobile) | Picks a date range; reads revenue and expense totals | GET `reads/reporting/income_statement` | `app_read` `reporting.income_statement`; `income_statement` |  |
| **REP-2** Balance sheet | `/app/tools/reports` (web + mobile) | Picks an as-at date | GET `reads/reporting/balance_sheet` | `app_read` `reporting.balance_sheet`; `balance_sheet` |  |
| **REP-3** Trial balance | `/app/tools/reports` (web + mobile) | Picks a date range; debits, credits, net by account | GET `reads/reporting/trial_balance` | `app_read` `reporting.trial_balance`; `trial_balance` |  |
| **REP-4** Receivables ageing | `/app/tools/reports` (web + mobile) | Buckets open invoices by days overdue | GET `reads/reporting/ar_aging` | `app_read` `reporting.ar_aging`; `sme.ar_aging` |  |
| **REP-5** Payables ageing | `/app/tools/reports` (web + mobile) | Buckets open bills by days overdue | GET `reads/reporting/ap_aging` | `app_read` `reporting.ap_aging`; `sme.ap_aging` |  |
| **REP-6** Customer statement | `/app/tools/reports` (web + mobile) | Picks a customer and range | GET `reads/reporting/customer_statement`; GET `reads/commercial/search_parties` | `app_read` `reporting.customer_statement`, `commercial.search_parties`; `sme.customer_statement` |  |
| **REP-7** Vendor statement | `/app/tools/reports` (web + mobile) | Picks a vendor and range | GET `reads/reporting/vendor_statement`; GET `reads/commercial/search_parties` | `app_read` `reporting.vendor_statement`, `commercial.search_parties`; `sme.vendor_statement` |  |
| **REP-8** Control tie-out | `/app/tools/reports` (web + mobile) | Compares AR/AP control accounts to subledgers | GET `reads/reporting/control_tie_out` | `app_read` `reporting.control_tie_out` |  |
| **REP-9** Print and Export CSV | `/app/tools/reports` (web) | Prints the table or exports it as a CSV file | none (UI-only) | `build_report` (table/chart in chat) | Export is client-side; the agent shows tables/charts inline instead. |
| **REP-10** Charts and ad-hoc tables in chat | Copilot (web) | Asks a question and gets a chart or table from any read | none (agent-only) | `app_read` + `build_report` | Agent-only; no screen. |

### Close

Route `/app/tools/close`. Period checklist, close preview, reopen, fiscal years.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **CLOSE-1** Close workspace overview | `/app/tools/close` (web + mobile) | Sees the current period, its state, the active close run and the checks | GET `reads/close/list_definitions`; GET `reads/close/get_run`; GET `reads/close/list_checks`; GET `reads/core/fiscal_periods` | `app_read` `close.list_definitions`, `close.get_run`, `close.list_checks`, `core.fiscal_periods` |  |
| **CLOSE-2** Set up the close checklist | `/app/tools/close` Set up checklist (web) | Creates and activates the starter checklist with the required sign-offs | POST `close.definition.create`; POST `close.definition.activate` | none: `close.definition.create` ALWAYS, `close.definition.activate` ALWAYS | Arms a control with no way back to draft. `close.definition.create`: Defines the close control framework: required_signoffs and exception_policy.waive_soft decide... `close.definition.activate`: Arms the control. There is no way back to DRAFT (transition_to_draft is refused)... |
| **CLOSE-3** Run the close checks | `/app/tools/close` Run / Re-run the checks (web + mobile) | Opens a close run and evaluates readiness; shows blockers and advisory findings | POST `close.run.open`; POST `close.readiness.evaluate` | none: `close.run.open` ALWAYS, `close.readiness.evaluate` PLANNED | `close.readiness.evaluate` (OFFER, built) is analysis-only and a good early tool. `close.run.open`: Workflow bookkeeping with no ledger effect, but nothing in the close domain cancels a run, and... `close.readiness.evaluate`: Records an analysis artifact only; no ledger or period state changes, and a later evaluation... |
| **CLOSE-4** Close the period | `/app/tools/close` Review and close (web + mobile) | Commits the period close after a clear preview | POST `close.period.commit` | none: `close.period.commit` EXCLUDE | `close.period.commit`: floor candidate or config/approval op; excluded until ADR-0011 is amended |
| **CLOSE-5** Request a reopen, approve it, reopen the period | `/app/tools/close` closed periods (web) | Asks to reopen with a reason; an approver decides; the period reopens | POST `close.period.request_reopen`; POST `workflow.approval.decide`; POST `close.period.reopen` | none: `close.period.request_reopen` EXCLUDE, `workflow.approval.decide` EXCLUDE, `close.period.reopen` EXCLUDE | PERSON-ONLY by design (`workflow.approval.decide`, `close.period.reopen`) `close.period.request_reopen`: floor candidate or config/approval op; excluded until ADR-0011 is amended |
| **CLOSE-6** Open the next fiscal year | `/app/tools/close` Fiscal years (web) | Opens the next year's periods | POST `close.fiscal_year.open`; GET `reads/core/fiscal_years` | none: `close.fiscal_year.open` ALWAYS; `app_read` `core.fiscal_years` | `close.fiscal_year.open`: Calendar configuration with no delete or undo command; a mistaken year stays... |
| **CLOSE-7** Closed periods list | `/app/tools/close` (web + mobile) | Lists closed periods | GET `reads/core/fiscal_periods` | `app_read` `core.fiscal_periods` |  |
| **CLOSE-8** Recovery pages (locked month, unknown outcome) | `/app/recovery/period-blocked`, `/app/recovery/unknown` (web) | Reads a command receipt after a timeout; opens the close checklist | GET `reads/commands/read_receipt` | `app_read` `commands.read_receipt` |  |
| **CLOSE-9** Edit/retire a checklist, attach evidence, record sign-off | No screen | Not available in the UI | POST `close.definition.revise`; POST `close.definition.retire`; POST `close.evidence.attach`; POST `close.signoff.record` | none: `close.definition.revise` ALWAYS, `close.definition.retire` ALWAYS, `close.evidence.attach` ALWAYS, `close.signoff.record` EXCLUDE | PERSON-ONLY by design (`close.signoff.record`) `close.definition.revise`: Can weaken a live control (lower required_signoffs, set waive_soft, mark checks SOFT or... `close.definition.retire`: Terminal: no edge leaves RETIRED and the code stays reserved... +1 more op reasons in Appendix A |

### Tax & rules

Route `/app/tools/tax` (Taxes): tabs "Prepare GST" (India only), "Your tax setup", "Installed rule packs". Tax packs are runtime data; registrations enable them.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **TAX-1** Prepare GST return (India) | `/app/tools/tax` Prepare GST (web + mobile) | Picks a return month, adds documents and records, reviews sections, saves a draft; no filing | GET `reads/tax/gst-draft`; POST `tax.gst.draft.save` | none: `tax.gst.draft.save` ALWAYS; `app_read` `tax.gst-draft`; `get_gst_draft`, `preview_gst_draft` (read); save is not offered | Filing a return is FLOOR (`tax.return.*.mark_filed` is reserved, not mounted). `tax.gst.draft.save`: review-only: never allowed without a person |
| **TAX-2** GST: read a document into the draft | GST step "Add documents" (web + mobile) | Extracts text from a source document; optionally sends it to the AI provider for field suggestions | POST `/api/v1/media/{id}/extract`; POST `/api/v1/media/{id}/suggest-fields` (ocr build) | `extract_document_text` |  |
| **TAX-3** GST: import GSTR-2B and match purchases | GST step evidence (web + mobile) | Imports a GSTR-2B JSON file; matches it to purchase records in the draft | none (UI-only) | none (client-side parse into the saved draft) |  |
| **TAX-4** GST: payment evidence and advances | GST steps (statement review, advances editor) (web + mobile) | Attaches bank-statement payments to records; checks advances received | none (UI-only) | none (client-side, saved with the draft) |  |
| **TAX-5** GST: import from Gmail (local runs only) | GST step "Add documents" (web) | Searches and imports email attachments | GET `/api/v1/local/gmail/{status,search,message,attachment}`; POST `connect\|disconnect` | none (local binary only) | Operator connection; not a model surface. |
| **TAX-6** GST: export the review package | GST final step (web + mobile) | Exports an offline review package | none (UI-only) | none (client-side) |  |
| **TAX-7** Tax setup wizard (profile) | `/app/tools/tax` Your tax setup (web) | Chooses country, entity kind, accounting profile, period, jurisdiction and rule sources; previews a calculation; saves a profile revision | GET `reads/tax/catalog`; GET `reads/tax/profile`; GET `reads/tax/preview`; POST `tax.profile.save` | none: `tax.profile.save` EXCLUDE; `app_read` `tax.catalog`, `tax.profile`, `tax.preview`; `get_tax_profile`, `list_profile_tax_engines`, `preview_profile_tax` (read); save not offered | Settings change that rewires tax treatment; a person saves it. `tax.profile.save`: floor candidate or config/approval op; excluded until ADR-0011 is amended |
| **TAX-8** Custom tax rules | Tax setup wizard rule editor (web) | Defines custom rules with components, rates, accounts and dates | POST `tax.profile.save` | none: `tax.profile.save` EXCLUDE; `create_tax_code`, `deactivate_tax_code` (UNGATED legacy tools; no screen) | SURPRISE: legacy tools change tax codes without policy review while the screen path is EXCLUDE. `tax.profile.save`: floor candidate or config/approval op; excluded until ADR-0011 is amended |
| **TAX-9** Tax registrations: enable, disable, upgrade | Tax setup, "Tax system" (web) | Enables a tax pack for a jurisdiction (creates codes and accounts), disables or upgrades it | GET `reads/tax/registrations`; GET `reads/tax/packs`; POST `tax.registration.enable`; POST `tax.registration.disable`; POST `tax.registration.upgrade` | none: `tax.registration.enable` EXCLUDE, `tax.registration.disable` EXCLUDE, `tax.registration.upgrade` EXCLUDE; `app_read` `tax.registrations`, `tax.packs`; `list_tax_registrations`, `list_tax_packs` (read); `enable_tax_pack` (UNGATED legacy tool) | SURPRISE: the agent can enable a pack through the legacy tool though the op is EXCLUDE. |
| **TAX-10** Installed rule packs inspector | `/app/tools/tax` Installed rule packs (web) | Browses packs, config rows and activation events | GET `reads/extensions/list_packs`; GET `reads/extensions/get_pack`; GET `reads/extensions/list_activations` | `app_read` `extensions.list_packs`, `extensions.get_pack`, `extensions.list_activations` |  |
| **TAX-11** Tax report | No screen (read exists) | Not available in the UI | GET `reads/tax/report` | `app_read` `tax.report`; `tax_report` | Read exists; no screen calls it. |
| **TAX-12** Resolve which tax code applies | No standalone screen (invoice line tax uses the same resolver) | Suggests a tax code for a supply with reasons | GET `reads/tax/resolve` | `app_read` `tax.resolve`; `resolve_tax`, `compute_tax`, `list_tax_codes`, `get_tax_code` |  |
| **TAX-13** Extension packs: register, activate, suspend, config | No screen | Not available in the UI | POST `extensions.packs.register`; POST `extensions.packs.activate`; POST `extensions.packs.suspend`; POST `extensions.config.append`; POST `extensions.config.review` | none: `extensions.packs.register` EXCLUDE, `extensions.packs.activate` EXCLUDE, `extensions.packs.suspend` ALWAYS, `extensions.config.append` EXCLUDE, `extensions.config.review` EXCLUDE | PERSON-ONLY by design (`extensions.config.review`) `extensions.packs.register`: The manifest is free JSON and declares config rows and advertised capabilities. `extensions.packs.activate`: Turns on tax and submission capabilities. Production activation of submission-class packs needs... +2 more op reasons in Appendix A |
| **TAX-14** Document series, payment terms, units (numbering and defaults) | Payment terms: Customers/Vendors record; series and units: no screen (web) | Payment terms are created in the party dialog; document series and units have no screen (units are a free-text code on an item) | POST `commercial.document_series.upsert`; POST `commercial.terms.upsert`; GET `reads/commercial/list_payment_terms`; GET `reads/commercial/get_series`; GET `reads/commercial/get_uom` | none: `commercial.document_series.upsert` EXCLUDE, `commercial.terms.upsert` ALWAYS; `app_read` `commercial.list_payment_terms`, `commercial.get_series`, `commercial.get_uom` | Series upsert is EXCLUDE; terms see PARTY-6. `commercial.document_series.upsert`: Fiscal numbering configuration, and requires_approval toggles the issue approval gate, so... `commercial.terms.upsert`: Overwrites a terms code in place, rebasing due dates and discounts for later drafts that... |

### Customers

Route `/app/tools/customers` and `/app/tools/customers/:id`. The same components serve Vendors.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **CUST-1** Customers list | `/app/tools/customers` (web + mobile) | Searches the list of customers, with a duplicate warning | GET `reads/commercial/list_contacts`; GET `reads/commercial/find_party_duplicates` | `app_read` `commercial.list_contacts`, `commercial.find_party_duplicates`; `sme.customer_statement` |  |
| **CUST-2** Add a customer | `/app/tools/customers` New customer (web + mobile) | Creates a customer with name, email, phone, notes | POST `commercial.party.create` | `party.create` |  |
| **CUST-3** Customer record | `/app/tools/customers/:id` (web) | Sees addresses, contact channels, tax numbers, terms, credit limit, duplicates | GET `reads/commercial/get_party`; GET `reads/commercial/find_party_duplicates` | `app_read` `commercial.get_party`, `commercial.find_party_duplicates` |  |
| **CUST-4** Edit customer details; add/remove address, email, phone, tax number | Customer record dialogs (web) | Edits details and sub-records (REMIT_TO addresses and tax identities are payment-redirect risks) | POST `commercial.party.update` | none: `commercial.party.update` ALWAYS | `commercial.party.update`: Can change REMIT_TO addresses, contact channels and tax identities, which is where... |
| **CUST-5** Deactivate or reactivate a customer | Customers list / record (web) | Sets status to inactive or active | POST `commercial.party.update` | none: `commercial.party.update` ALWAYS | `commercial.party.update`: Can change REMIT_TO addresses, contact channels and tax identities, which is where... |
| **CUST-6** Import customers from CSV | `/app/tools/customers` Import CSV (web) | Previews rows (create/update/duplicate/invalid) and imports | GET `reads/commercial/preview_party_import`; POST `commercial.party.import_rows` | none: `commercial.party.import_rows` ALWAYS; `app_read` `commercial.preview_party_import` | `commercial.party.import_rows`: Creates and updates many parties from a file in one transaction... |
| **CUST-7** Edit several customers at once | `/app/tools/customers` Edit selected (web) | Changes status, roles, payment terms, default currency or tax treatment for a selection | POST `commercial.party.bulk_update` | none: `commercial.party.bulk_update` ALWAYS | `commercial.party.bulk_update`: One patch (status, roles, terms, tax treatment) over up to 500 parties... |
| **CUST-8** Merge duplicate customers | Customer record > Merge (web) | Merges a duplicate into the record | POST `commercial.party.merge` | none: `commercial.party.merge` ALWAYS | `commercial.party.merge`: Folds one party into another via an alias; no unmerge... |
| **CUST-9** Payment terms (create and default) | Customer record dialog (web) | Creates a terms code (days until due) and sets the default terms | POST `commercial.terms.upsert`; GET `reads/commercial/list_payment_terms` | none: `commercial.terms.upsert` ALWAYS; `app_read` `commercial.list_payment_terms` | `commercial.terms.upsert`: Overwrites a terms code in place, rebasing due dates and discounts for later drafts that... |

### Vendors

Route `/app/tools/vendors` and `/app/tools/vendors/:id`; mirrors Customers. Vendor-specific: payees and bank details.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **VEN-1** Vendors list | `/app/tools/vendors` (web + mobile) | Searches vendors, with a duplicate warning | GET `reads/commercial/list_contacts`; GET `reads/commercial/find_party_duplicates` | `app_read` `commercial.list_contacts`, `commercial.find_party_duplicates`; `sme.vendor_statement` |  |
| **VEN-2** Add a vendor | `/app/tools/vendors` New vendor; bill entry (web + mobile) | Creates a vendor | POST `commercial.party.create` | `party.create` |  |
| **VEN-3** Vendor record, edit, deactivate, merge, import, bulk edit | `/app/tools/vendors/:id` (web) | Same dialogs as CUST-3 to CUST-9 on a vendor | GET `reads/commercial/get_party`; POST `commercial.party.update`; POST `commercial.party.merge`; POST `commercial.party.import_rows`; POST `commercial.party.bulk_update` | none: `commercial.party.update` ALWAYS, `commercial.party.merge` ALWAYS, `commercial.party.import_rows` ALWAYS, `commercial.party.bulk_update` ALWAYS; `app_read` `commercial.get_party` | `commercial.party.update`: Can change REMIT_TO addresses, contact channels and tax identities, which is where... `commercial.party.merge`: Folds one party into another via an alias; no unmerge... +2 more op reasons in Appendix A |
| **VEN-4** Payee bank details | Prepare payment > Add bank details (web) | Registers a beneficiary with sealed bank details; reads payees | GET `reads/commercial/list_beneficiaries`; POST `commercial.bank_detail.store`; POST `commercial.beneficiary.register` | none: `commercial.bank_detail.store` EXCLUDE, `commercial.beneficiary.register` EXCLUDE; `app_read` `commercial.list_beneficiaries`‡ | Secrets and payment destinations are never an AI surface; the payee read is denied to the agent (‡). PERSON-ONLY by design (`commercial.bank_detail.store`, `commercial.beneficiary.register`) |
| **VEN-5** Revise or retire a payee; map contacts; import legacy contacts | No screen | Not available in the UI | POST `commercial.beneficiary.revise`; POST `commercial.contact.map`; POST `commercial.contacts.import` | none: `commercial.beneficiary.revise` EXCLUDE, `commercial.contact.map` EXCLUDE, `commercial.contacts.import` EXCLUDE | PERSON-ONLY by design (`commercial.beneficiary.revise`) `commercial.contact.map`: Legacy-migration plumbing. The binding never changes once claimed (INSERT ON CONFLICT DO... `commercial.contacts.import`: Bulk, migration-era operation creating many parties and append-only mappings... |

### Items

Route `/app/tools/items`.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **ITEM-1** Items list | `/app/tools/items` (web) | Searches products and services with default price and tax | GET `reads/commercial/list_catalog_items` | `app_read` `commercial.list_catalog_items` |  |
| **ITEM-2** Create or edit an item | `/app/tools/items` New item / Edit (web) | Sets code, kind, name, description, tax category, unit, currency, default price | POST `commercial.catalog.upsert` | none: `commercial.catalog.upsert` ALWAYS | Upserts overwrite price rows in place. `commercial.catalog.upsert`: Master data that feeds invoice amounts. Upserts overwrite in place (item and price rows), so a... |
| **ITEM-3** Track stock for an item | Item dialog "Stock item" (web) | Creates the stock item and links it to the catalog item | POST `inventory.item.create`; POST `commercial.catalog.link_stock`; GET `reads/inventory/stock_defaults` | none: `inventory.item.create` ALWAYS, `commercial.catalog.link_stock` ALWAYS; `app_read` `inventory.stock_defaults` | `inventory.item.create` needs `entity:manage`, which a reach tool must not hold. `inventory.item.create`: Binds the three ledger accounts every later movement for the item posts against (accounting... `commercial.catalog.link_stock`: Links a sellable item to its stock item, which decides what documents and stock movements refer... |
| **ITEM-4** Update a stock item | No screen | Not available in the UI | POST `inventory.item.update` | none: `inventory.item.update` ALWAYS | `inventory.item.update`: Re-pointing accounts changes where all future movements post... |

### Inventory

Routes `/app/tools/inventory`, `/inventory/items/:id`, `/inventory/warehouses`, `/inventory/turnaround`.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **INV-1** Stock and costs overview | `/app/tools/inventory` (web + mobile) | Sees on-hand by item, movements, reservations and transfers | GET `reads/inventory/list_items`; GET `reads/inventory/list_balances`; GET `reads/inventory/list_movements`; GET `reads/inventory/list_reservations`; GET `reads/inventory/list_transfers` | `app_read` `inventory.list_items`, `inventory.list_balances`, `inventory.list_movements`, `inventory.list_reservations`, `inventory.list_transfers` |  |
| **INV-2** Item stock detail | `/app/tools/inventory/items/:id` (web + mobile) | Sees balance per warehouse and the movement journal | GET `reads/inventory/get_item`; GET `reads/inventory/get_balance`; GET `reads/inventory/list_movements` | `app_read` `inventory.get_item`, `inventory.get_balance`, `inventory.list_movements` |  |
| **INV-3** Receive stock | Inventory page > Receive stock (web) | Books stock in to a warehouse against a credit account | POST `inventory.receipt` | none: `inventory.receipt` ALWAYS | `inventory.receipt`: Posts a ledger journal and folds a weighted-average layer in one transaction... |
| **INV-4** Move stock between locations | Inventory page > Move stock (web) | Dispatches a transfer | POST `inventory.transfer.dispatch`; GET `reads/inventory/list_locations` | none: `inventory.transfer.dispatch` PLANNED; `app_read` `inventory.list_locations` | `inventory.transfer.dispatch`: Same-entity asset move, no journal (transfers.rs doc)... |
| **INV-5** Receive or cancel a transfer in transit | Transfers in transit (web) | Receives the transferred stock or cancels the transfer | POST `inventory.transfer.receive`; POST `inventory.transfer.cancel` | none: `inventory.transfer.receive` ALWAYS, `inventory.transfer.cancel` PLANNED | `inventory.transfer.receive`: Asserts physical arrival and changes the destination weighted average. There is no un-receive... `inventory.transfer.cancel`: Compensating command for dispatch. Terminal for that transfer, but the stock can be dispatched... |
| **INV-6** Count stock / write off stock | Inventory page dialogs (web) | Posts a stock count or a write-off against an offset account | POST `inventory.adjust` | none: `inventory.adjust` ALWAYS | `inventory.adjust`: Writes stock up or down against a free-choice offset account (shrink expense, landed-cost... |
| **INV-7** Reorder rules | Inventory page, Reorder rules (web) | Sets, changes or removes a rule (reorder point, quantity, lead time, vendor) | POST `inventory.replenishment.set`; GET `reads/inventory/reorder_suggestions` | none: `inventory.replenishment.set` EXCLUDE; `app_read` `inventory.reorder_suggestions` | `inventory.replenishment.set`: Sets the thresholds the AI drafts reorders against, so a model cannot change its own trigger... |
| **INV-8** Items to reorder list | Inventory page (web) | Sees projected availability and the suggested order | GET `reads/inventory/reorder_suggestions` | `app_read` `inventory.reorder_suggestions` |  |
| **INV-9** Warehouses and locations | `/app/tools/inventory/warehouses` (web) | Lists warehouses and locations; creates a warehouse or a location; deactivates a warehouse | GET `reads/inventory/list_warehouses`; GET `reads/inventory/list_locations`; POST `inventory.warehouse.create`; POST `inventory.location.create`; POST `inventory.warehouse.deactivate` | none: `inventory.warehouse.create` ALWAYS, `inventory.location.create` ALWAYS, `inventory.warehouse.deactivate` ALWAYS; `app_read` `inventory.list_warehouses`, `inventory.list_locations` | `inventory.warehouse.create`: No money or ledger effect, but a warehouse can only be deactivated once empty and never... `inventory.location.create`: No money and no ledger effect, but no deactivate command exists... +1 more op reasons in Appendix A |
| **INV-10** Costing method | Inventory page (setup banner) (web) | Sets the costing policy once | POST `inventory.costing_policy.set`; GET `reads/inventory/active_costing_policy` | none: `inventory.costing_policy.set` EXCLUDE; `app_read` `inventory.active_costing_policy` | Accounting policy; a person decides. `inventory.costing_policy.set`: Declares an accounting policy that every later movement stamps and folds under... |
| **INV-11** Stock by age | Inventory page (web) | Sees stock bucketed by age | GET `reads/inventory/stock_aging` | `app_read` `inventory.stock_aging` |  |
| **INV-12** Turnaround reports | `/app/tools/inventory/turnaround` (web) | Stock turns and days on hand; order-to-delivery; PO-to-receipt cycle times | GET `reads/inventory/turnaround`; GET `reads/sales/order_cycle`; GET `reads/procurement/po_cycle` | `app_read` `inventory.turnaround`, `sales.order_cycle`, `procurement.po_cycle` |  |
| **INV-13** Issue stock, reserve, release a reservation, register a source document | No screen | Not available in the UI | POST `inventory.issue`; POST `inventory.reserve`; POST `inventory.reservation.release`; POST `inventory.source_document.register` | none: `inventory.issue` ALWAYS, `inventory.reserve` PLANNED, `inventory.reservation.release` PLANNED, `inventory.source_document.register` ALWAYS | `inventory.issue`: Posts COGS, or takes customer-returned goods back at the layer's average, at a value derived at... `inventory.reserve`: No ledger and no money; only moves qty_reserved and appends a reservation event... +2 more op reasons in Appendix A |

### Sales

Routes `/app/tools/sales`, `/app/tools/sales/:id`. Sales orders, deliveries and invoices from orders.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **SALE-1** Sales orders list | `/app/tools/sales` (web) | Pages through orders, filtered by status and customer | GET `reads/sales/list_orders` | `app_read` `sales.list_orders` |  |
| **SALE-2** New sales order | `/app/tools/sales` New sales order (web) | Picks customer, dates, warehouse, lines with quantity, unit, discount and price | POST `sales.order.create`; GET `reads/commercial/list_catalog_items` | `sales.create_order`; `app_read` `commercial.list_catalog_items` |  |
| **SALE-3** Edit a draft order | Order page > Edit order (web) | Replaces a draft's terms and lines | POST `sales.order.update` | none: `sales.order.update` PLANNED | Update/undo path missing. `sales.order.update`: Edits a draft with no ledger effect; not offered this phase. |
| **SALE-4** Confirm an order | Order page > Confirm order (web) | Numbers the order and earmarks stock | POST `sales.order.confirm` | none: `sales.order.confirm` ALWAYS | `sales.order.confirm`: Commits to a customer: numbers the order and can earmark stock. Nothing is posted. |
| **SALE-5** Order detail | `/app/tools/sales/:id` (web) | Sees lines, ordered/delivered/returned/invoiced and deliveries | GET `reads/sales/get_order`; GET `reads/sales/list_deliveries`; GET `reads/sales/get_delivery` | `app_read` `sales.get_order`, `sales.list_deliveries`, `sales.get_delivery` |  |
| **SALE-6** Deliver goods | Order page; invoice page (web) | Records a delivery: issues stock at cost, posts cost of goods sold | POST `sales.delivery.record`; GET `reads/sales/invoice_fulfilment` | none: `sales.delivery.record` ALWAYS; `app_read` `sales.invoice_fulfilment` | `sales.delivery.record`: Issues stock to a customer and posts cost of goods sold... |
| **SALE-7** Return delivered goods | Order page (web) | Takes part or all of a delivery back into stock | POST `sales.delivery.return` | none: `sales.delivery.return` ALWAYS | `sales.delivery.return`: Brings delivered stock back at its issued value and reverses cost of goods sold... |
| **SALE-8** Invoice an order | Order page (web) | Drafts one invoice for what was delivered | POST `sales.order.invoice` | `sales.invoice_order` (needs an approval) | `sales.order.invoice`: Drafts an invoice for what was delivered with no ledger effect; not offered this phase. |
| **SALE-9** Deliver goods against an issued invoice | Invoice detail goods-to-deliver card (web) | Issues the stock lines of an issued invoice | POST `commercial.document.fulfill`; GET `reads/sales/invoice_fulfilment` | none: `commercial.document.fulfill` ALWAYS; `app_read` `sales.invoice_fulfilment` | `commercial.document.fulfill`: With stock lines it issues stock and posts COGS... |
| **SALE-10** Cancel or close an order | Order page (web) | Cancels a draft or confirmed order; closes a part-delivered one | POST `sales.order.cancel`; POST `sales.order.close` | none: `sales.order.cancel` ALWAYS, `sales.order.close` ALWAYS | `sales.order.cancel`: Ends a commitment to a customer and frees its reserved stock. There is no reopen command. `sales.order.close`: Closes an order short and cancels what was not delivered. Terminal. |
| **SALE-11** Quotes: convert a quote to an invoice | No screen | Not available in the UI | POST `receivables.quote.convert` | none: `receivables.quote.convert` ALWAYS | `receivables.quote.convert`: Non-posting, so low risk, but not cleanly compensable: ar_document_conversions is append-only... |
| **SALE-12** Revenue contracts and schedules; credits; billing runs | No screen | Not available in the UI | POST `revenue.contract.create`; POST `revenue.contract.activate`; POST `revenue.contract.modify`; POST `revenue.contract.cancel`; +6 more ops (Appendix A) | none: 10 ops (ALWAYS 7, EXCLUDE 2, PLANNED 1; Appendix A) | `revenue.contract.create`: Nothing posts until activation, and cancel compensates at zero position, so it is proposable... `revenue.contract.activate`: The go-live switch for automated posting (schedule scan and the worker then post journals)... +8 more op reasons in Appendix A |
| **SALE-13** Receivable open-item handling: write-off, close, promise, resolve dispute | No screen (UI shows promised date and dispute state only) | Not available in the UI | POST `receivables.open_item.write_off`; POST `receivables.open_item.close`; POST `receivables.open_item.promise`; POST `receivables.open_item.resolve_dispute`; +6 more ops (Appendix A) | none: 10 ops (ALWAYS 7, EXCLUDE 1, PLANNED 2; Appendix A) | `promise` is the easiest early tool. `receivables.open_item.write_off`: Converts a customer debt into expense: a posted journal and an accounting judgement, always... `receivables.open_item.close`: Lifecycle housekeeping with no journal. Live documents can only close at zero residual with no... +8 more op reasons in Appendix A |

### Purchases

Routes `/app/tools/purchases`, `/app/tools/purchases/:id`. Orders, requests (requisitions), receiving and bill matching.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **PUR-1** Purchase orders list | `/app/tools/purchases` Orders (web) | Pages through orders, filtered by status and vendor | GET `reads/procurement/list_pos` | `app_read` `procurement.list_pos` |  |
| **PUR-2** New purchase order | `/app/tools/purchases` New purchase order (web) | Picks vendor, currency, reference, lines (quantity, unit, price, account), over-receipt tolerance | POST `procurement.po.create` | `procurement.create_order` |  |
| **PUR-3** Submit an order for approval | Order page (web) | Asks for approval | POST `procurement.po.submit` | `procurement.submit_order` (needs an approval) | `procurement.po.submit`: Approval request only; budget commitment happens only when a person approves... |
| **PUR-4** Approve or reject an order | Order page (web) | An approver decides | POST `procurement.po.decide` | none: `procurement.po.decide` EXCLUDE | PERSON-ONLY by design (`procurement.po.decide`) |
| **PUR-5** Cancel an order | Order page (web) | Cancels with a reason | POST `procurement.po.cancel` | none: `procurement.po.cancel` ALWAYS | `procurement.po.cancel`: Terminal and releases budget commitments a person approved; there is no reopen... |
| **PUR-6** Order detail | `/app/tools/purchases/:id` (web) | Sees lines (ordered, received, returned, billed, cancelled), receipts, matches and history | GET `reads/procurement/get_po`; GET `reads/procurement/list_po_lines`; GET `reads/procurement/list_receipts`; GET `reads/procurement/get_receipt`; GET `reads/procurement/list_receipt_lines`; GET `reads/procurement/list_matches` | `app_read` `procurement.get_po`, `procurement.list_po_lines`, `procurement.list_receipts`, `procurement.get_receipt`, `procurement.list_receipt_lines`, `procurement.list_matches` |  |
| **PUR-7** Receive goods / return goods | Order page dialogs (web) | Records a delivery note: stock and goods-received-not-invoiced posted in one step; or returns goods | POST `procurement.receipt.receive` | none: `procurement.receipt.receive` ALWAYS | `procurement.receipt.receive`: Attests a physical arrival or return and posts the stock and GRNI journals in one step, so a... |
| **PUR-8** Put received goods into stock | Receipt page (web) | Puts an approved receipt's stock lines into a warehouse | POST `procurement.match.receive` | none: `procurement.match.receive` ALWAYS | `procurement.match.receive`: Posts a journal and creates inventory movements, and the credit account is a caller-supplied... |
| **PUR-9** Match a bill to a purchase order | Bill review > Match; Match bill dialog (web) | Checks bill lines against order and receipt lines (price, quantity); applies the match | POST `procurement.match.apply`; GET `reads/procurement/match_policy`; GET `reads/procurement/list_match_lines`; GET `reads/procurement/list_matches` | none: `procurement.match.apply` ALWAYS; `app_read` `procurement.match_policy`, `procurement.list_match_lines`, `procurement.list_matches` | `procurement.match.apply`: In-tolerance matches apply without an approval step, and matcher.apply calls... |
| **PUR-10** Approve or reject a match | Bill review match section (web) | Approves or rejects a held match | POST `procurement.match.decide` | none: `procurement.match.decide` EXCLUDE | PERSON-ONLY by design (`procurement.match.decide`) |
| **PUR-11** Goods-received-not-invoiced tie-out | Purchases page (web) | Compares received, billed and ledger | GET `reads/procurement/match_tie_out` | `app_read` `procurement.match_tie_out` |  |
| **PUR-12** Purchase requests (requisitions) | `/app/tools/purchases` Requests; mobile `/procurement` (web + mobile) | Lists requests and opens one (lines, events); creates a new request | POST `procurement.requisition.create`; GET `reads/procurement/list_requisitions`; GET `reads/procurement/get_requisition` | `procurement.create_requisition`; `app_read` `procurement.list_requisitions`, `procurement.get_requisition` |  |
| **PUR-13** Submit, decide, convert or cancel a request | No screen (creation only) | Not available in the UI | POST `procurement.requisition.submit`; POST `procurement.requisition.decide`; POST `procurement.requisition.convert`; POST `procurement.requisition.cancel`; POST `procurement.requisition.retry_reserve`; POST `procurement.po.retry_commit` | `procurement.submit_requisition` (needs an approval), `procurement.requisition.decide` EXCLUDE, `procurement.requisition.convert` ALWAYS, `procurement.requisition.cancel` ALWAYS, `procurement.requisition.retry_reserve` PLANNED, `procurement.po.retry_commit` PLANNED | PERSON-ONLY by design (`procurement.requisition.decide`) `procurement.requisition.submit`: Approval request only; the reservation happens only after a person decides... `procurement.requisition.convert`: Consumes the requisition (terminal CONVERTED) and lets the caller choose vendor and unit prices... +3 more op reasons in Appendix A |
| **PUR-14** Budgets, match policy, tolerance, mark billed or paid | No screen | Not available in the UI | POST `procurement.budget.create`; POST `procurement.budget.close`; POST `procurement.match.policy.set`; POST `procurement.receipt.decide_tolerance`; +3 more ops (Appendix A) | none: 7 ops (ALWAYS 1, EXCLUDE 6; Appendix A) | PERSON-ONLY by design (`procurement.receipt.decide_tolerance`) `procurement.budget.create`: Configuration that defines the spending limit the agent itself would draw against... `procurement.budget.close`: Budget configuration (policy:manage). No reopen command exists (budget_already_closed on... +4 more op reasons in Appendix A |

### Projects

Route `/app/tools/projects` (read-only: project list and profitability).

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **PROJ-1** Projects list | `/app/tools/projects` (web + mobile) | Searches projects by code or name and status | GET `reads/projects/list_projects` | `app_read` `projects.list_projects` |  |
| **PROJ-2** Project profitability | `/app/tools/projects` project card (web + mobile) | Sees one project's figures | GET `reads/projects/get_project` | `app_read` `projects.get_project` |  |
| **PROJ-3** Budgets, cost centres, WIP evaluations | Mobile Projects (lookups) (web + mobile) | Looks up a budget, cost centre or WIP evaluation by id/code | GET `reads/projects/get_budget`; GET `reads/projects/get_cost_center`; GET `reads/projects/get_cost_center_by_code`; GET `reads/projects/get_wip_evaluation` | `app_read` `projects.get_budget`, `projects.get_cost_center`, `projects.get_cost_center_by_code`, `projects.get_wip_evaluation` |  |
| **PROJ-4** Create or run anything in Projects | No screen on web or mobile | Not available in the UI | POST `projects.project.create`; POST `projects.project.transition`; POST `projects.time.create`; POST `projects.time.price`; +38 more ops (Appendix A) | none: 42 ops (ALWAYS 28, EXCLUDE 6, PLANNED 8; Appendix A) | 42 write ops and no screen: SURPRISE, the whole domain is API-only (web and mobile). `projects.project.create`: Writes accounting dimension values and a dimension set used to tag ledger lines, sets privacy... `projects.project.transition`: HOLD and RESUME are reversible, but CLOSE and CANCEL are terminal (terminal projects reject new... +40 more op reasons in Appendix A |

### Assets

Route `/app/tools/assets` (read-only schedules and lease adapter profiles).

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **ASSET-1** Asset schedules | `/app/tools/assets` Schedules (web + mobile) | Lists depreciation/amortisation schedules; opens the current version | GET `reads/assets/list_schedules`; GET `reads/assets/current_version` | `app_read` `assets.list_schedules`, `assets.current_version` |  |
| **ASSET-2** Lease adapter profiles | `/app/tools/assets` Adapter profiles (web + mobile) | Lists profiles and opens one | GET `reads/assets/list_profiles`; GET `reads/assets/get_profile` | `app_read` `assets.list_profiles`, `assets.get_profile` |  |
| **ASSET-3** Register, capitalise, dispose, impair, lease, deferrals, post occurrences | No screen | Not available in the UI | POST `assets.asset.register`; POST `assets.asset.capitalize`; POST `assets.asset.dispose`; POST `assets.asset.impair`; +9 more ops (Appendix A) | none: 13 ops (ALWAYS 7, EXCLUDE 6; Appendix A) | PERSON-ONLY by design (`assets.lease.profile.enable`) `assets.asset.register`: Defines cost, residual, useful life, method and the three accounts (asset, expense, accumulated... `assets.asset.capitalize`: Posts the full asset cost to the ledger across books. No uncapitalize command... +10 more op reasons in Appendix A |

### Treasury

Route `/app/tools/treasury` (Cash ahead). Read-only.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **TRE-1** Cash positions | `/app/tools/treasury` (web + mobile) | Sees available, booked, expected in, expected out, disclosures | GET `reads/treasury/cash_positions` | `app_read` `treasury.cash_positions`; `sme.cash_movement` |  |
| **TRE-2** Cash accounts | `/app/tools/treasury` Accounts (web + mobile) | Lists declared cash accounts | GET `reads/treasury/list_cash_accounts` | `app_read` `treasury.list_cash_accounts` |  |
| **TRE-3** Forecast runs and detail | `/app/tools/treasury` Forecast runs (web + mobile) | Lists runs; opens one | GET `reads/treasury/list_forecast_runs`; GET `reads/treasury/get_forecast` | `app_read` `treasury.list_forecast_runs`, `treasury.get_forecast` |  |
| **TRE-4** Transfer suggestions | `/app/tools/treasury` (web + mobile) | Lists suggestions by status | GET `reads/treasury/list_suggestions` | `app_read` `treasury.list_suggestions` |  |
| **TRE-5** Scenario evaluations | `/app/tools/treasury` (web + mobile) | Lists scenario results | GET `reads/treasury/list_scenario_evaluations` | `app_read` `treasury.list_scenario_evaluations` |  |
| **TRE-6** Run a forecast, declare cash accounts, assumptions, suggestions | No screen | Not available in the UI | POST `treasury.forecast.run`; POST `treasury.scenario.evaluate`; POST `treasury.cash_accounts.declare`; POST `treasury.assumptions.register`; +3 more ops (Appendix A) | none: 7 ops (ALWAYS 5, PLANNED 2; Appendix A) | `forecast.run` and `scenario.evaluate` are analysis-only. `treasury.forecast.run`: It is a derived, deterministic artifact with no ledger or money effect... `treasury.scenario.evaluate`: It is a what-if over recorded inputs and is never blended into the projection... +5 more op reasons in Appendix A |
| **TRE-7** FX: rates, revaluation, foreign-currency payments | No screen | Not available in the UI | POST `fx.rates.manual`; POST `fx.rates.publish`; POST `fx.revaluation.run`; POST `fx.revaluation.reverse`; +4 more ops (Appendix A) | none: 8 ops (ALWAYS 7, EXCLUDE 1; Appendix A); `exchange_rate` (live rate lookup) | `fx.rates.manual`: It is accounting configuration, append-only and superseded only by a newer version... `fx.rates.publish`: It is a feed-operator action gated by policy:manage... +6 more op reasons in Appendix A |

### Group

Route `/app/tools/group`. Read-only consolidation.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **GRP-1** Consolidation groups | `/app/tools/group` (web + mobile) | Lists groups and opens one (members, account mappings, elimination rules) | GET `reads/consolidation/list_groups`; GET `reads/consolidation/get_group`; GET `reads/consolidation/list_members` | `app_read` `consolidation.list_groups`, `consolidation.get_group`, `consolidation.list_members` |  |
| **GRP-2** Consolidation runs and member coverage | `/app/tools/group` Runs (web + mobile) | Lists runs and a run's sources | GET `reads/consolidation/list_runs`; GET `reads/consolidation/list_run_sources` | `app_read` `consolidation.list_runs`, `consolidation.list_run_sources` |  |
| **GRP-3** Create groups, members, mappings, rules; execute a run | No screen | Not available in the UI | POST `consolidation.group.create`; POST `consolidation.group.activate`; POST `consolidation.group.archive`; POST `consolidation.member.add`; +8 more ops (Appendix A) | none: 12 ops (ALWAYS 8, EXCLUDE 3, PLANNED 1; Appendix A) | PERSON-ONLY by design (`consolidation.elimination_rule.review`) `consolidation.group.create`: Accounting structure: reporting currency, FX rate version and rounding account... `consolidation.group.activate`: Arms consolidation runs. The boundary table lists no capability (A:233) but the handler... +9 more op reasons in Appendix A |
| **GRP-4** Intercompany operations | No screen | Not available in the UI | POST `intercompany.operation.prepare`; POST `intercompany.operation.commit`; POST `intercompany.operation.compensate`; POST `intercompany.operation.compensation_required`; +3 more ops (Appendix A) | none: 7 ops (ALWAYS 5, EXCLUDE 2; Appendix A) | PERSON-ONLY by design (`intercompany.counterpart.accept`, `intercompany.counterpart.reject`) `intercompany.operation.prepare`: No ledger effect, but it fixes counterpart and amount for a cross-entity transfer and no cancel... `intercompany.operation.commit`: A real journal, plus a cross-entity event that creates an acceptance approval on the... +3 more op reasons in Appendix A |

### Automations

Route `/app/tools/automations`. Automations are rows; the UI turns on three AI triggers (an automation whose action is an agent run).

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **AUTO-1** Automations list | `/app/tools/automations` Rules (web + mobile) | Lists automations and their state | GET `reads/copilot/list_automations` | `app_read` `copilot.list_automations` |  |
| **AUTO-2** Automation detail and recent jobs | `/app/tools/automations` (web + mobile) | Opens one and reads its recent jobs | GET `reads/copilot/get_automation`; GET `reads/copilot/automation_jobs` | `app_read` `copilot.get_automation`, `copilot.automation_jobs` |  |
| **AUTO-3** Turn an AI trigger on or pause it | `/app/tools/automations` and AI settings (Documents you upload, Bank imports, Daily review) (web) | Registers (if none can run) then activates; or suspends | POST `agent.automation.register`; POST `agent.automation.activate`; POST `agent.automation.suspend` | none: `agent.automation.register` EXCLUDE, `agent.automation.activate` EXCLUDE, `agent.automation.suspend` EXCLUDE | No self-escalation: a model never schedules its own runs. PERSON-ONLY by design (`agent.automation.register`, `agent.automation.activate`, `agent.automation.suspend`) |
| **AUTO-4** Custom automations and triggers | No screen (only the three fixed triggers) | Not available in the UI | POST `agent.automation.import`; POST `agent.automation.cancel`; POST `agent.automation.disable` | none: `agent.automation.import` EXCLUDE, `agent.automation.cancel` EXCLUDE, `agent.automation.disable` EXCLUDE | Arbitrary triggers/rules: API-only; the UI shows "Review your automations" and sends the person to Copilot. PERSON-ONLY by design (`agent.automation.import`, `agent.automation.cancel`, `agent.automation.disable`) |
| **AUTO-5** Trigger runs needing attention | Notifications / AI activity (web + mobile) | Sees runs that stopped and need a person | GET `/api/v1/copilot/trigger-runs` | none (UI-only) |  |
| **AUTO-6** Eval datasets and runs | No screen (operator) | Not available in the UI | GET `reads/copilot/get_eval_dataset`; GET `reads/copilot/get_eval_run`; POST `agent.eval.dataset.register`; POST `agent.eval.run.queue` | none: `agent.eval.dataset.register` EXCLUDE, `agent.eval.run.queue` EXCLUDE; `app_read` `copilot.get_eval_dataset`, `copilot.get_eval_run` | Spends model budget; runbook `docs/finance-os/operations/live-evals.md`. PERSON-ONLY by design (`agent.eval.dataset.register`) `agent.eval.run.queue`: It spends model budget. Every cap is mandatory and bounded, but starting paid runs is not a... |

### AI activity & settings

Routes `/app/ask/activity`, `/app/ask/settings`. What the AI did, how autonomous it is, and what it remembers.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **AI-1** AI activity log | `/app/ask/activity` (web + mobile) | Filters the log by outcome, channel and date; sees what Copilot read, proposed and changed | GET `reads/copilot/ai_activity` | `app_read` `copilot.ai_activity` |  |
| **AI-2** Undo, Correct or "Looks right" on a log entry | `/app/ask/activity` (web + mobile) | Same as HOME-5 / HOME-6 / HOME-7 | POST `agent.activity.undo`; POST `agent.activity.acknowledge` | none: `agent.activity.undo` EXCLUDE, `agent.activity.acknowledge` EXCLUDE | PERSON-ONLY by design (`agent.activity.undo`, `agent.activity.acknowledge`) |
| **AI-3** Autonomy preset | `/app/ask/settings` Autonomy (web) | Chooses "Review everything" or "Routine on its own" with a journal cap; confirms the change | GET `reads/workflow/autonomy`; POST `workflow.policy.apply_preset` | none: `workflow.policy.apply_preset` EXCLUDE; `app_read` `workflow.autonomy` | Mobile shows the words only (always-person list, never list). A model never edits autonomy (ADR-0011 item 5). PERSON-ONLY by design (`workflow.policy.apply_preset`) |
| **AI-4** Custom policy sets and approval rules | No screen (presets only) | Not available in the UI | GET `reads/workflow/get_policy_set`; GET `reads/workflow/list_policy_rules`; POST `workflow.policy.upsert_set`; POST `workflow.policy.activate`; POST `workflow.policy.evaluate` | none: `workflow.policy.upsert_set` EXCLUDE, `workflow.policy.activate` EXCLUDE, `workflow.policy.evaluate` EXCLUDE; `app_read` `workflow.get_policy_set`, `workflow.list_policy_rules` | Policy editing is API-only and person-only. PERSON-ONLY by design (`workflow.policy.upsert_set`, `workflow.policy.activate`, `workflow.policy.evaluate`) |
| **AI-5** Model in use | `/app/ask/settings` Model (web) | Lists the models available and which is the default | GET `/api/v1/copilot/models` | none (UI-only; chosen in the composer) |  |
| **AI-6** Available tools (reach check) | `/app/ask/settings` details (web) | Lists tool domains and counts | GET `/api/v1/copilot/capabilities` | none (UI-only) |  |
| **AI-7** Saved notes (memory) | `/app/ask/settings` Notes (web) | Lists the person's private notes; forgets one | GET `reads/copilot/list_my_memory_notes`; POST `agent.memory.forget` | none: `agent.memory.forget` EXCLUDE; `app_read` `copilot.list_my_memory_notes` | The agent can add a note (`memory.remember`, always held for a person); only the person forgets. PERSON-ONLY by design (`agent.memory.forget`) |
| **AI-8** Save a note (agent-only) | Copilot chat (web) | Copilot proposes a note about the person; the person approves it | POST `agent.memory.record` | `memory.remember` |  |
| **AI-9** Review or approve/reject queue, work items, previews | Audit page lists them; Tasks decides (web) | Read-only inspection | GET `reads/workflow/list_previews`; GET `reads/workflow/list_work_items`; GET `reads/workflow/list_approvals` | `app_read` `workflow.list_previews`, `workflow.list_work_items`, `workflow.list_approvals` | Work-item and approval writes are EXCLUDE (person-only). |
| **AI-10** Workflow plumbing: request or revoke approvals, work items, previews, execute | No screen (engine and worker ops) | Not available in the UI | POST `workflow.approval.request`; POST `workflow.approval.revoke`; POST `workflow.approvals.expire_overdue`; POST `workflow.execute`; +7 more ops (Appendix A) | none: 11 ops (EXCLUDE 11; Appendix A) | Internal to the gate and the review queue; never a model surface. PERSON-ONLY by design (`workflow.approval.request`, `workflow.approval.revoke`, `workflow.approvals.expire_overdue`) |

### Audit

Route `/app/tools/audit` (auditor workspace). Read-only.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **AUD-1** Approvals | `/app/tools/audit` (web + mobile) | Filters approvals by state | GET `reads/workflow/list_approvals` | `app_read` `workflow.list_approvals` |  |
| **AUD-2** Work items | `/app/tools/audit` (web + mobile) | Lists work items by queue/status | GET `reads/workflow/list_work_items` | `app_read` `workflow.list_work_items` |  |
| **AUD-3** Policy decisions | `/app/tools/audit` (web + mobile) | Lists what the policy decided for each write | GET `reads/workflow/list_policy_decisions` | `app_read` `workflow.list_policy_decisions` |  |
| **AUD-4** Dead letters (stuck jobs) | `/app/tools/audit` (web + mobile) | Lists open dead letters | GET `reads/jobs/list_open`; POST `workflow.dead_letter.resolve` | none: `workflow.dead_letter.resolve` EXCLUDE; `app_read` `jobs.list_open` | Resolve has no screen. PERSON-ONLY by design (`workflow.dead_letter.resolve`) |
| **AUD-5** Controls and findings | `/app/tools/audit` (web + mobile) | Lists control definitions, evaluations and findings | GET `reads/controls/list_definitions`; GET `reads/controls/list_evaluations`; GET `reads/controls/list_findings` | `app_read` `controls.list_definitions`, `controls.list_evaluations`, `controls.list_findings` |  |
| **AUD-6** Command trail by command id | `/app/tools/audit` (web + mobile) | Looks up a command's receipt, audit events and effects | GET `reads/commands/get_receipt`; GET `reads/commands/list_audit_for_command`; GET `reads/commands/list_effects` | `app_read` `commands.get_receipt`, `commands.list_audit_for_command`, `commands.list_effects` |  |
| **AUD-7** Run, seed or acknowledge controls | No screen | Not available in the UI | POST `controls.evaluate`; POST `controls.seed`; POST `controls.definitions.register`; POST `controls.alerts.acknowledge` | none: `controls.evaluate` ALWAYS, `controls.seed` EXCLUDE, `controls.definitions.register` EXCLUDE, `controls.alerts.acknowledge` ALWAYS | `controls.evaluate`: needs an administrative capability; review-only `controls.seed`: Docs call re-seeding a no-op, but seed_defaults calls register for each builtin, and register... +2 more op reasons in Appendix A |
| **AUD-8** What-if scenarios and temporal snapshots | No screen | Not available in the UI | POST `simulation.scenario.open`; POST `simulation.scenario.run`; POST `simulation.scenario.post`; POST `simulation.scenario.apply`; POST `temporal.snapshot.capture`; GET `reads/simulation/list_scenarios`; GET `reads/temporal/list_manifests` | none: `simulation.scenario.open` PLANNED, `simulation.scenario.run` PLANNED, `simulation.scenario.post` PLANNED, `simulation.scenario.apply` EXCLUDE, `temporal.snapshot.capture` PLANNED; `app_read` `simulation.list_scenarios`, `temporal.list_manifests` | `simulation.scenario.open`: Isolated by type, registration and storage guard triggers... `simulation.scenario.run`: Row and time caps park a breaching run instead of running unbounded... +3 more op reasons in Appendix A |

### Settings / Team / Invites / Email-in

Route `/app/settings` (Workspace settings): Company, Team, Email-in, Connections (local runs), Appearance.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **SET-1** Company profile | `/app/settings` Company (web + mobile) | Reads legal name, functional currency, accounting timezone, country pack | GET `reads/context/get_entity_profile` | `app_read` `context.get_entity_profile` |  |
| **SET-2** Preferences: currency, country, financial year start, business type | `/app/settings` Preferences (web + mobile) | Edits workspace preferences with optimistic concurrency | GET/PUT `/api/v1/preferences` | none (no read tool, no write op; REST only) | Gap: the agent cannot read or change workspace preferences; add `app_read`-style read and a held write. |
| **SET-3** Access summary (my role and scopes) | `/app/settings` Access (web + mobile) | Sees what this membership can do | GET `/api/v2/finance/capabilities` | none (UI-only) |  |
| **SET-4** Team members and roles | `/app/settings` Team (web) | Lists people; changes a role (owner, finance manager, data entry, auditor, accountant CA); removes a person | GET `/api/v2/finance/identity/members`; POST `.../members/{id}/role`, `.../members/{id}/end` | none (identity API; person-only) | PERSON-ONLY by design (requires `entity:manage` and a human principal). |
| **SET-5** Invite links | `/app/settings` Team > Invite someone (web) | Creates a role-bound link with a note and expiry (max 168 h, 20 open); revokes a link | GET/POST `/api/v2/finance/identity/invite-links`; POST `.../{id}/revoke` | none (identity API; person-only) | PERSON-ONLY by design. |
| **SET-6** Email-in address and verified senders | `/app/settings` Email-in (web) | Reads the workspace address; replaces it; adds or removes a verified sender | GET `reads/evidence/inbound_email`; POST `evidence.inbound.route.rotate`; POST `evidence.inbound.sender.add`; POST `evidence.inbound.sender.remove` | none: `evidence.inbound.route.rotate` EXCLUDE, `evidence.inbound.sender.add` EXCLUDE, `evidence.inbound.sender.remove` EXCLUDE; `app_read` `evidence.inbound_email`‡ | The read is on the agent denylist (‡): the address embeds the routing token. PERSON-ONLY by design (`evidence.inbound.route.rotate`, `evidence.inbound.sender.add`, `evidence.inbound.sender.remove`) |
| **SET-7** Cloud AI connection (local runs only) | `/app/settings` Connections (web) | Connects or disconnects the cloud AI provider | GET `/api/v1/local/status`; POST `/api/v1/local/cloud/{connect,disconnect}` | none (local binary only) | Credential flow; never a model surface. |
| **SET-8** Notifications | Shell bell (HOME-10) (web) | Only the in-app bell exists; no email or push settings | none (UI-only) | none (no such setting exists) | Gap: no notification preferences anywhere in the product. |
| **SET-9** Appearance | HOME-12 (web) | Light / dark / system | none (UI-only) | none (UI-only) |  |
| **SET-10** Fiscal year, currency, country, business type | Preferences (SET-2); onboarding (web + mobile) | Set at onboarding and editable in Preferences | `/api/v1/preferences`; POST `/api/v2/finance/identity/provision-company` at onboarding | none |  |
| **SET-11** Operator: hard-cutover migration | No screen | Not available in the UI | POST `migration.open`; POST `migration.status`; POST `migration.preflight`; POST `migration.backup`; GET `reads/migration/list_operations`; +10 more ops (Appendix A) | none: 14 ops (EXCLUDE 13, PLANNED 1; Appendix A); `app_read` `migration.list_operations` | Operator-only hard-cutover tooling (EXCLUDE); `migration.status` is PLANNED as a read-like status. `migration.open`: Operator plane (migration:operate scope,. ADR-0010 hard cutover is a person-run program. `migration.status`: The only migration op with no operator gate. Not currently a read tool. Low value to a model... +12 more op reasons in Appendix A |

### Workspace

Routes `/app/workspace`, `/app/join`, `/app/onboarding`, and the choose-workspace step after sign-in.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **WS-1** Sign in / sign out | Auth screens; shell menu (web + mobile) | Signs in (OAuth, email code on dev) and out | `/auth/callback`, `/dev/token` | none (identity) |  |
| **WS-2** List and switch workspaces | `/app/workspace`; shell workspace switcher (web + mobile) | Lists workspaces and switches the active one | GET `/auth/tenants` | none (identity) |  |
| **WS-3** Create a workspace (onboarding) | `/app/onboarding` (web + mobile) | Names the business, picks currency, country, financial year start and business type; waits for provisioning | POST `/api/v2/finance/identity/{organizations,provision-company}`; GET `.../provisioning/{id}` | none (identity) |  |
| **WS-4** Join a workspace by invite | `/app/join` (web) | Accepts an invitation token | POST `/auth/invitations/{token}/accept` | none (identity) |  |
| **WS-5** Initialize the books | No screen | Opens the first book | POST `books.initialize` | none: `books.initialize` EXCLUDE | `books.initialize`: Activation cannot be undone (book_already_initialized guard... |

### Copilot itself

Route `/app/ask` and the dock on every screen. Durable conversations and runs over `/api/v1/copilot/*`, events over SSE.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **COP-1** Chat with Copilot | `/app/ask`; dock (web + mobile) | Sends a message; follows the streamed run; stops it | POST `/api/v1/copilot/conversations[/{id}/runs]`; GET `.../runs/{id}/events`; POST `.../runs/{id}/cancel` | n/a (this is the agent) |  |
| **COP-2** Choose the mode: Ask, Analyze or Act (default Act) | Composer (web + mobile) | Ask and Analyze are read-only; Act can stage changes | none (UI-only) | n/a | Write tools are hidden in Ask/Analyze by the run loop. |
| **COP-3** Choose the model | Composer (web) | Picks from `/api/v1/copilot/models` | GET `/api/v1/copilot/models` | n/a |  |
| **COP-4** Attach a file or add a document | Composer (web + mobile) | Attaches files for the run or hands a document to the AP flow | POST `/api/v1/media` | `extract_document_text` |  |
| **COP-5** Reference a record in the message | Composer reference picker (web) | Puts an invoice, bill, party, journal etc. in context | none (UI-only) | n/a |  |
| **COP-6** Review a proposed change | `/app/ask/proposal`, `/result`, `/cancelled` (web + mobile) | Reads the readable change preview; approves or rejects | POST `/api/v1/copilot/proposals/{id}/approve\|reject` | n/a (person decides) | PERSON-ONLY by design. |
| **COP-7** Chat history | `/app/ask/history` (web + mobile) | Lists and reopens earlier chats; starts a new one | GET `/api/v1/copilot/conversations[/{id}]` | n/a |  |
| **COP-8** Edit and resend a message | Thread (web) | Resends an edited message | none (UI-only) | n/a |  |
| **COP-9** Suggested prompts (welcome) | Empty chat (web + mobile) | Taps a starter prompt | none (UI-only) | n/a |  |
| **COP-10** Live web and rates | Chat (web) | Asks for current information | none (agent-only) | `web_search`, `web_fetch`, `exchange_rate`, `current_datetime` | Agent-only; gated by `COPILOT_WEB_TOOLS`. |
| **COP-11** Find the right screen | Chat (web) | Asks where to do something; the agent links the screen | none (agent-only) | `app_screens` | Agent-only; 42 screens listed with the tool that covers each. |
| **COP-12** Read any app list or record; draw a chart or table | Chat (web) | Asks for any list a screen shows | none (agent-only) | `app_reads`, `app_read`, `build_report` | Agent-only; all REST reads, see Appendix B. |

### Admin / operator

App `apps/admin` over `/api/v2/admin/*`. Platform-operator only (platform_admins); not part of a customer workspace.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **ADM-1** Overview metrics | Admin Overview (web) | Signups and usage over a period | GET `/api/v2/admin/metrics/overview` | none (operator-only) |  |
| **ADM-2** Tenants: list, detail, AI usage, suspend, reactivate | Admin Tenants (web) | Finds a tenant; suspends or reactivates with a reason | GET `/tenants[/{id}[/ai-usage]]`; POST `/tenants/{id}/{suspend,reactivate}` | none (operator-only) |  |
| **ADM-3** Users: list, detail, activate, deactivate | Admin Users (web) | Activates or deactivates an account with a reason | GET `/users[/{id}]`; POST `/users/{id}/{activate,deactivate}` | none (operator-only) |  |
| **ADM-4** Plans and prices | Admin Plans (web) | Creates, edits, archives plans and prices | GET/POST `/plans`; PATCH `/plans/{id}`; POST `/plans/{id}/{archive,prices}`, `/prices/{id}/archive` | none (operator-only) |  |
| **ADM-5** Subscriptions | Admin Subscriptions (web) | Assigns or cancels a tenant's subscription | GET `/subscriptions`; PUT `/tenants/{id}/subscription`; POST `.../subscription/cancel` | none (operator-only) |  |
| **ADM-6** AI providers and models | Admin AI providers (web) | Adds a provider from presets, discovers models, tests, sets default, edits, deletes | GET/POST `/ai/providers`; PATCH/DELETE `/ai/providers/{id}`; POST `.../{set-default,test}`; GET `/ai/presets`; POST `/ai/models/discover` | none (operator-only) |  |
| **ADM-7** Admin audit log | Admin Audit (web) | Reads operator actions | GET `/audit` | none (operator-only) |  |
| **ADM-8** Revoke an admin session | Admin shell (web) | Ends the operator session | POST `/session/revoke` | none (operator-only) |  |

### Mobile-only

Differences of the Expo app (`apps/mobile`). It has no product capability the web lacks; these are native behaviours and a few screens arranged differently.

| Feature | Where in the UI (route / screen) | What the person does | API (GET read path or POST command op) | Agent today | Gap / decision |
|---|---|---|---|---|---|
| **MOB-1** Native file picker for uploads | Mobile Upload, Banking, GST evidence (web) | Picks a document with the OS picker (expo-document-picker) and uploads it | POST `/api/v1/media` | see DOC-1 | Same API as web. |
| **MOB-2** Share the GST review package | Mobile Tax (web) | Hands the export to the OS share sheet (expo-sharing) | none (UI-only) | none (client-side) |  |
| **MOB-3** More hub with Sign out | Mobile `/more` (web) | Opens every expert tool from one grouped list; signs out and clears the workspace | none (UI-only) | none (UI-only) | Web has the same entries in the sidebar and a shell menu. |
| **MOB-4** Banking session as its own screen | Mobile `/banking/session` (web) | Runs the matching session on a separate screen (web: panel inside Bank) | POST `recon.session.open`; POST `recon.candidates.generate`; POST `recon.session.close` | none: `recon.session.open` ALWAYS, `recon.candidates.generate` PLANNED, `recon.session.close` ALWAYS | Same ops as BANK-5, BANK-6, BANK-10. `recon.session.open`: It asserts statement balances, and they gate close... `recon.candidates.generate`: It writes only proposals and session membership, with no money or ledger effect, and commit... +1 more op reasons in Appendix A |
| **MOB-5** Procurement screen | Mobile `/procurement` (web) | Lists and creates purchase requests only (no order screens on mobile) | POST `procurement.requisition.create`; GET `reads/procurement/list_requisitions` | `procurement.create_requisition`; `app_read` `procurement.list_requisitions` | Same as PUR-12. |
| **MOB-6** Secure token storage; streaming over `expo/fetch` SSE | Platform plumbing (web) | Keeps the session in SecureStore; streams run events | none (UI-only) | n/a |  |
| **MOB-7** Screens the mobile app lacks | Web only (web) | Items, sales orders, purchase orders, warehouses, turnaround, claims list, party record, bulk party edit/import/merge, close reopen and fiscal year, tax setup/registrations/rule packs, team and invites, email-in, AI triggers, autonomy preset, memory notes | none (UI-only) | n/a | Mobile parity gap, not an agent gap. |

## 4. Summary by area

Each op is counted once, in the first area that lists it. "Reads covered" means reads the area's rows use that the `app_read` registry serves today (the rest carry † or ‡).

| Area | Features | Reads used | Reads covered by `app_read` | Writes listed | Writes with an agent tool | Writes OFFER-able, not built (ALWAYS or PLANNED) | Writes person-only by design | Writes otherwise excluded or internal | No-screen rows |
|---|---|---|---|---|---|---|---|---|---|
| Home | 12 | 6 | 6 | 3 | 0 | 0 | 2 | 1 | 0 |
| Tasks / Needs you | 8 | 1 | 1 | 3 | 0 | 0 | 3 | 0 | 0 |
| Money in | 21 | 18 | 18 | 13 | 5 | 8 | 0 | 0 | 2 |
| Money out | 12 | 12 | 12 | 11 | 1 | 8 | 0 | 2 | 1 |
| Documents / evidence | 10 | 7 | 7 | 10 | 0 | 7 | 1 | 2 | 2 |
| Bank | 12 | 10 | 10 | 14 | 2 | 10 | 0 | 2 | 1 |
| Payments | 10 | 10 | 9 | 21 | 1 | 9 | 4 | 7 | 3 |
| Expenses | 8 | 7 | 7 | 11 | 1 | 6 | 1 | 3 | 1 |
| Accounting & journal | 8 | 10 | 10 | 10 | 1 | 6 | 0 | 3 | 2 |
| Reports | 10 | 9 | 9 | 0 | 0 | 0 | 0 | 0 | 0 |
| Close | 9 | 6 | 6 | 12 | 0 | 8 | 2 | 2 | 1 |
| Tax & rules | 14 | 14 | 14 | 12 | 0 | 3 | 1 | 8 | 3 |
| Customers | 9 | 5 | 5 | 4 | 0 | 4 | 0 | 0 | 0 |
| Vendors | 5 | 4 | 3 | 3 | 0 | 0 | 1 | 2 | 1 |
| Items | 4 | 2 | 2 | 4 | 0 | 4 | 0 | 0 | 1 |
| Inventory | 13 | 15 | 15 | 14 | 0 | 12 | 0 | 2 | 1 |
| Sales | 13 | 6 | 6 | 30 | 1 | 26 | 0 | 3 | 3 |
| Purchases | 14 | 12 | 12 | 22 | 2 | 11 | 4 | 5 | 2 |
| Projects | 4 | 6 | 6 | 42 | 0 | 36 | 0 | 6 | 1 |
| Assets | 3 | 4 | 4 | 13 | 0 | 7 | 1 | 5 | 1 |
| Treasury | 7 | 6 | 6 | 15 | 0 | 14 | 0 | 1 | 2 |
| Group | 4 | 5 | 5 | 19 | 0 | 14 | 3 | 2 | 2 |
| Automations | 6 | 5 | 5 | 8 | 0 | 0 | 7 | 1 | 2 |
| AI activity & settings | 10 | 8 | 8 | 17 | 1 | 0 | 16 | 0 | 2 |
| Audit | 8 | 12 | 12 | 10 | 0 | 6 | 1 | 3 | 2 |
| Settings / Team / Invites / Email-in | 11 | 3 | 2 | 17 | 0 | 1 | 3 | 13 | 1 |
| Workspace | 5 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 1 |
| Copilot itself | 12 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| Admin / operator | 8 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| Mobile-only | 7 | 1 | 1 | 0 | 0 | 0 | 0 | 0 | 0 |
| **Total** | 277 | 204 | 179 | 338 | 15 | 200 | 50 | 73 | 38 |

## 5. Next tools to build: the 25 most useful writes still missing

Ranked by how often a person would ask for it in chat. Every tool follows the existing reach pattern (a hand-written, digest-bound wrapper in `finance/copilot/reach/tools/`, `Review::Always` where noted, staged through `workflow.preview.create` then `policy::evaluate_and_record`, undo by compensating command). ALWAYS rows need an ADR-0011 amendment first (see the 19 November 2026 amendment and the two 2 December 2026 amendments for the pattern). The ADR also notes that update, upsert and approval operations stay out because the undo of the activity log covers creation only.

| Rank | Op | What a person says | Safe or unsafe under ADR-0011 | What blocks it |
|---|---|---|---|---|
| 1 | `commercial.document.issue` (ALWAYS) | Issue the invoice you just drafted | ALWAYS. Customer-binding and tax-relevant: it burns a gap-free legal number a void never recycles; compensable by void or credit note. Fits a `Review::Always` tool with a digest-bound approval. | Needs the draft id and version (from `ar.draft_invoice`'s receipt or `app_read commercial.list_headers`); an ADR-0011 amendment moving it to OFFER; the preview must show totals, tax and number. |
| 2 | `payables.bill.submit` (OFFER, built) | Submit this bill for approval | OFFER (built as `payables.submit_bill`). Requests an approval and executes nothing financial; the approver spec is fixed to capability `bill:approve`. Safe. | Needs the bill id (from `payables.register_bill` or `app_read payables.list_bills`); a thin wrapper plus a readable preview. Nothing structural. |
| 3 | `receivables.open_item.promise` (OFFER, built) | Customer promised to pay on the 20th | OFFER (built as `ar.record_promise`). Informational collections note; never moves money, never blocks. A later promise overwrites it. | Needs the open-item id (`app_read receivables.list_open_items`). A promise cannot be cleared, only overwritten, so the preview should say so. |
| 4 | `commercial.document.update` (PLANNED) | Change the quantity and due date on that draft | PLANNED. Draft-only and non-posting, but it replaces all lines when `lines` is present, so the preview must show the full before/after diff. | Update/undo path missing: the activity log can undo only creation. Needs a draft id; undo would be another update (needs an inverse payload kept in the preview). |
| 5 | `payments.prepare` (ALWAYS) | Pay Acme's two open bills on Friday | ALWAYS. Moves no money and posts nothing, but pins a payee and a funding account in front of an approver. Release stays FLOOR, so a person still releases. | The payee list is denied to the agent (`commercial.list_beneficiaries` exposes bank details), so it needs a safe payee read or server-side payee resolution by vendor; also a funding account, connector, value date; ADR amendment ALWAYS to OFFER; digest binding of payee and amount. |
| 6 | `commercial.party.update` (ALWAYS) | Update this customer's email and phone | ALWAYS. Contact channels, REMIT_TO addresses and tax identities are where payment-redirect and tax-identity fraud sits; every field is an overwrite. | Split it: a safe-fields tool (name, notes, email, phone) first; REMIT_TO and tax identities stay out. Needs `expected_version` and a before/after preview; no undo path. |
| 7 | `recon.candidates.generate` (OFFER, built) | Find matches for my bank lines | OFFER (built as `recon.find_matches`). Writes only proposals and session membership; commit later revalidates under the pinned policy. No money or ledger effect. | Needs an OPEN session id; `recon.session.open` is ALWAYS because statement balances gate close. Pair with a read of `reconciliation.session_matches`. |
| 8 | `banking.import.stage` (ALWAYS) | Import the statement I attached | ALWAYS. Posts no journal, but staging queues a worker job that parses then commits automatically; bank lines are append-only. | Needs the attached file as a media object plus `evidence.register`; no undo for committed lines; amendment ALWAYS to OFFER with a row-count preview. |
| 9 | `expenses.claim.submit` (OFFER, built) | Submit the expense claim I just registered | OFFER (built as `expenses.submit_claim`). Creates commercial drafts plus an approval request; no journal. | Needs the claim id from `expenses.register_claim`; the wrapper must pin `policy_set_name` server-side (decision row). |
| 10 | `sales.order.confirm` (ALWAYS) | Confirm sales order SO-12 | ALWAYS. Commits to a customer: numbers the order and can earmark stock. Nothing is posted. | Needs the order id from `sales.create_order`; the number is not reusable, so a person approves; amendment to OFFER. |
| 11 | `sales.order.invoice` (OFFER, built) | Invoice what we delivered on SO-12 | OFFER (built as `sales.invoice_order`). Drafts an invoice for what was delivered; no ledger effect. | Needs delivered quantities (`app_read sales.order_cycle`); creates a draft that `commercial.document.issue` would later issue. |
| 12 | `procurement.po.submit` (OFFER, built) | Send PO-7 for approval | OFFER (built as `procurement.submit_order`). Approval request only; budget commitment happens only when a person approves. Compensable by `po.cancel`. | Needs the PO id from `procurement.create_order`. Straight wrapper. |
| 13 | `commercial.catalog.upsert` (ALWAYS) | Add a new item or change a price | ALWAYS. Master data that feeds invoice amounts; upserts overwrite price rows in place, so a bad price silently changes later drafts. | Make it create-only first (reject an existing code); needs a price-change diff in the preview and an undo for overwrites. |
| 14 | `close.readiness.evaluate` (OFFER, built) | Am I ready to close March? | OFFER (built as `close.check_readiness`). Records an analysis artifact only; a later evaluation supersedes it. No ledger or period state changes. | Needs an open close run (`close.run.open` is ALWAYS) or the tool must open none; read result through `app_read close.list_checks`. |
| 15 | `evidence.extract` (PLANNED) | Read this attached bill and tell me what is in it | PLANNED. Produces only an extraction-run record that still needs human review; dedupes on version, parser and model. | Needs the evidence object (`evidence.register` is ALWAYS); the extraction budget (model spend) must be capped per run. |
| 16 | `payables.bill.post` (ALWAYS) | Post the approved bill | ALWAYS. Posts a journal and creates a liability; only runs on an APPROVED bill whose approval was decided by someone with the capability. | Needs an APPROVED bill; terminal (no un-post except cancel/credit); amendment to OFFER; preview must show the journal. |
| 17 | `receivables.open_item.close` (PLANNED) | Close this open item, it is settled | PLANNED. Lifecycle housekeeping with no journal; live documents close only at zero residual with no open dispute. | Needs the open-item id; server already refuses a non-zero residual. |
| 18 | `payables.open_item.hold` (OFFER, built) | Hold payment on the Acme bill | OFFER (built as `payables.hold_payment`). A protective brake that only blocks payment and creates a work item; compensable by `release_hold`. | `release_hold` is ALWAYS, so the AI can hold but only a person releases; needs the open-item id. |
| 19 | `core.accounts.upsert` (ALWAYS) | Add an account "Bank charges" | ALWAYS. Accounting configuration; the upsert silently overwrites name and type of an existing number. | Offer create-only (fail if the number exists); needs `ledger:write`; no deactivate in the UI to undo. |
| 20 | `commercial.document.discard` (ALWAYS) | Throw away that draft invoice | ALWAYS. Drafts are non-posting but the delete is physical (lines, taxes, header) with no tombstone beyond the receipt. | Needs the draft id; undo impossible once deleted, so a person approves; low risk beyond the lost draft. |
| 21 | `inventory.adjust` (ALWAYS) | Count stock: 40 on hand for item X in Main | ALWAYS. Writes stock up or down against a free-choice offset account (shrink expense, landed-cost clearing), so it can hide a loss. | Needs item, warehouse, offset account and quantity; the preview must name the offset account and valuation impact; no reverse command. |
| 22 | `recon.match.reject` (PLANNED) | That match is wrong, reject it | PLANNED. Pre-commit, no money or ledger effect; terminal for that candidate. | Needs the match id and its observed row_version (like `sme.preview_confirm_match`). |
| 23 | `procurement.requisition.submit` (OFFER, built) | Submit my purchase request | OFFER (built as `procurement.submit_requisition`). Approval request only; the reservation happens after a person decides. A rejected request may be re-requested. | Needs the requisition id from `procurement.create_requisition`. Straight wrapper. |
| 24 | `treasury.forecast.run` (PLANNED) | Run a 13-week cash forecast | PLANNED. Derived, deterministic artifact with no ledger or money effect; each call with a new key writes a run. | Run rows accumulate: needs a per-day cap; read back with `app_read treasury.get_forecast`. |
| 25 | `sales.delivery.record` (ALWAYS) | Record delivery of SO-12 from Main | ALWAYS. Issues stock to a customer and posts cost of goods sold; a delivery cannot be edited, only returned. | Needs confirmed order and warehouse; posts COGS so keep `Review::Always`; amendment to OFFER with a stock-and-cost preview. |

Just missed the top 25: `expenses.claim.post`, `payables.bill.cancel`, `procurement.receipt.receive`, `inventory.receipt`, `tax.gst.draft.save` (review-only), `evidence.register`, `recon.session.open`, `commercial.terms.upsert`, `inventory.item.create` (blocked by `entity:manage`).

Also worth building on the read side: add the 24 missing reads to the `app_read` registry (finding 1); a read and a held write for workspace preferences (finding 7); and a payee read that returns only id and display name, because `commercial.list_beneficiaries` is on the denylist (it exposes bank-account details), which is what blocks a `payments.prepare` tool from picking a payee. Still to review for the denylist: `commands.get_receipt` and `commands.read_receipt` (raw command payloads) and `integrations.get_dispatch_by_intent` (provider references).

## Appendix A. Every command op

One row per mounted op: its decision, the agent tool (if any) and the features that use it. Reasons are the shortened `reach/decisions.rs` text. Person-only ops are marked.

| Op | Decision | Agent tool | Used by | Reason (shortened) |
|---|---|---|---|---|
| `agent.activity.acknowledge` | EXCLUDE PERSON-ONLY |  | HOME-6, AI-2 | A person's review of AI work; the model never marks its own work as reviewed... |
| `agent.activity.undo` | EXCLUDE PERSON-ONLY |  | HOME-5, AI-2 | A person's undo of AI work; the model never undoes its own work. Excluded by prefix. |
| `agent.automation.activate` | EXCLUDE PERSON-ONLY |  | AUTO-3 | Excluded by prefix agent.automation.*. The boundary table lists no capability (A:77) but the ha... |
| `agent.automation.cancel` | EXCLUDE PERSON-ONLY |  | AUTO-4 | Excluded by prefix. Terminal. |
| `agent.automation.disable` | EXCLUDE PERSON-ONLY |  | AUTO-4 | Excluded by prefix. DISABLED cannot be re-activated because activate only accepts NEEDS_REVIEW... |
| `agent.automation.import` | EXCLUDE PERSON-ONLY |  | AUTO-4 | Excluded by prefix. Creates an automation row that a person must still review. |
| `agent.automation.register` | EXCLUDE PERSON-ONLY |  | AUTO-3 | Excluded by prefix. Scheduling its own future runs is self-escalation. |
| `agent.automation.suspend` | EXCLUDE PERSON-ONLY |  | AUTO-3 | Excluded by prefix. Suspending is a safe-direction kill switch, but the prefix rule is delibera... |
| `agent.eval.dataset.register` | EXCLUDE PERSON-ONLY |  | AUTO-6 | approved_by_kind and approved_by_id are free strings the caller types, so a model could... |
| `agent.eval.run.queue` | EXCLUDE |  | AUTO-6 | It spends model budget. Every cap is mandatory and bounded, but starting paid runs is not a... |
| `agent.memory.forget` | EXCLUDE PERSON-ONLY |  | AI-7 | Forgetting is the person's control; a model never removes memory. |
| `agent.memory.record` | OFFER | `memory.remember` | AI-8 | tool memory.remember: a private note, always held for a person |
| `agent.suggestion.reject` | EXCLUDE PERSON-ONLY |  | TASK-6 | A person's decision to pass on an AI suggestion; the model never rejects its own suggestion... |
| `assets.asset.capitalize` | ALWAYS |  | ASSET-3 | Posts the full asset cost to the ledger across books. No uncapitalize command... |
| `assets.asset.dispose` | EXCLUDE |  | ASSET-3 | Terminal status change plus multi-line journal with gain or loss at a caller-supplied proceeds... |
| `assets.asset.impair` | EXCLUDE |  | ASSET-3 | Accounting judgement that hits P&L and is irreversible... |
| `assets.asset.register` | ALWAYS |  | ASSET-3 | Defines cost, residual, useful life, method and the three accounts (asset, expense, accumulated... |
| `assets.deferral.register` | ALWAYS |  | ASSET-3 | Creates a schedule that will post amortization or accrual journals against caller-named... |
| `assets.deferral.settle` | EXCLUDE |  | ASSET-3 | Posts a reversal to a caller-named contra account and settles the deferral terminally... |
| `assets.lease.activate` | ALWAYS |  | ASSET-3 | Creates the schedule and occurrence grid that later post lease journals; no deactivate command... |
| `assets.lease.profile.create` | EXCLUDE |  | ASSET-3 | Declares which lease features an adapter covers, which the later review-gated enable and... |
| `assets.lease.profile.enable` | EXCLUDE PERSON-ONLY |  | ASSET-3 | Unlocks lease postings; requires a human specialist-review attestation by design... |
| `assets.lease.register` | ALWAYS |  | ASSET-3 | Contract facts only, but no cancel command and it fixes the accounts later postings use... |
| `assets.occurrence.post` | ALWAYS |  | ASSET-3 | Routine month-end posting of a precomputed amount, but irreversible: a posted occurrence cannot... |
| `assets.occurrence.post_due` | ALWAYS |  | ASSET-3 | Batch: many journals in one command, total not in the payload... |
| `assets.schedule.revise` | EXCLUDE |  | ASSET-3 | Accounting-estimate change. Blocker: the handler verifies the approval against a digest that... |
| `banking.account.open` | OFFER | `bank.open_account` | BANK-2 | tool bank.open_account: adds a bank account on an active asset account, always held for a person |
| `banking.account.update` | ALWAYS |  | BANK-12 | Re-pointing ledger_account_id or clearing_account_id changes where future reconciliation... |
| `banking.import.commit` | EXCLUDE |  | BANK-3 | Redundant with the stage job, which commits automatically. Bank lines are append-only, may be fl... |
| `banking.import.parse` | EXCLUDE |  | BANK-3 | Redundant for a model: banking.import.stage enqueues the job that runs parse then commit. It is... |
| `banking.import.stage` | ALWAYS |  | DOC-8, BANK-3 | It posts no journal, but staging queues a worker job that runs parse then commit, so statement... |
| `books.adjustment.post` | ALWAYS |  | ACC-8 | Ledger write outside the one approval-bound path the gate supports (grounding::execute only... |
| `books.batch.post` | ALWAYS |  | ACC-8 | Posts to the primary ledger as a synthetic journal.post with claim_id None and approval_id... |
| `books.initialize` | EXCLUDE |  | ACC-8, WS-5 | Activation cannot be undone (book_already_initialized guard... |
| `books.map.activate` | ALWAYS |  | ACC-8 | Changes how every later batch posts across books... |
| `books.map.create` | ALWAYS |  | ACC-8 | Inert until activated, but it consumes a unique (entity, source_kind, version) slot and drafts... |
| `books.secondary.create` | ALWAYS |  | ACC-8 | Accounting configuration with no compensating command: OPS has no book archive, close or delete... |
| `close.definition.activate` | ALWAYS |  | CLOSE-2 | Arms the control. There is no way back to DRAFT (transition_to_draft is refused)... |
| `close.definition.create` | ALWAYS |  | CLOSE-2 | Defines the close control framework: required_signoffs and exception_policy.waive_soft decide... |
| `close.definition.retire` | ALWAYS |  | CLOSE-9 | Terminal: no edge leaves RETIRED and the code stays reserved... |
| `close.definition.revise` | ALWAYS |  | CLOSE-9 | Can weaken a live control (lower required_signoffs, set waive_soft, mark checks SOFT or... |
| `close.evidence.attach` | ALWAYS |  | CLOSE-9 | Append-only with no detach command. The evidence gate treats an attachment with no check_key as... |
| `close.fiscal_year.open` | ALWAYS |  | CLOSE-6 | Calendar configuration with no delete or undo command; a mistaken year stays... |
| `close.period.commit` | EXCLUDE |  | CLOSE-4 | floor candidate or config/approval op; excluded until ADR-0011 is amended |
| `close.period.reopen` | EXCLUDE PERSON-ONLY |  | CLOSE-5 | Privileged access change that re-enables posting into a closed period... |
| `close.period.request_reopen` | EXCLUDE |  | CLOSE-5 | floor candidate or config/approval op; excluded until ADR-0011 is amended |
| `close.readiness.evaluate` | OFFER |  | CLOSE-3 | Records an analysis artifact only; no ledger or period state changes, and a later evaluation... |
| `close.run.open` | ALWAYS |  | CLOSE-3 | Workflow bookkeeping with no ledger effect, but nothing in the close domain cancels a run, and... |
| `close.signoff.record` | EXCLUDE PERSON-ONLY |  | CLOSE-9 | floor candidate or config/approval op; excluded until ADR-0011 is amended |
| `commercial.account_role.map` | EXCLUDE |  | ACC-8 | Accounting configuration: the only place financial semantics attach to accounts, so one call... |
| `commercial.bank_detail.store` | EXCLUDE PERSON-ONLY |  | PAY-3, VEN-4 | seals bank details into the vault; secrets are never an AI surface |
| `commercial.beneficiary.register` | EXCLUDE PERSON-ONLY |  | PAY-3, VEN-4 | Creates a payment destination that later payments.prepare / payments.payment.record can pin... |
| `commercial.beneficiary.revise` | EXCLUDE PERSON-ONLY |  | VEN-5 | Changes where money goes and cascades into approvals (APPROVAL_STALE beneficiary_moved)... |
| `commercial.catalog.link_stock` | ALWAYS |  | ITEM-3 | Links a sellable item to its stock item, which decides what documents and stock movements refer... |
| `commercial.catalog.upsert` | ALWAYS |  | ITEM-2 | Master data that feeds invoice amounts. Upserts overwrite in place (item and price rows), so a... |
| `commercial.contact.map` | EXCLUDE |  | VEN-5 | Legacy-migration plumbing. The binding never changes once claimed (INSERT ON CONFLICT DO... |
| `commercial.contacts.import` | EXCLUDE |  | VEN-5 | Bulk, migration-era operation creating many parties and append-only mappings... |
| `commercial.document.cancel_replace` | ALWAYS |  | IN-18 | Composes a void (irreversible, reverses standing allocations and absorbs the residual) with a... |
| `commercial.document.correct` | EXCLUDE | `sme.preview_correct_document` (preview) | IN-17 | Posts a journal and a legal document number and reduces what a customer owes... |
| `commercial.document.discard` | ALWAYS |  | IN-4 | Drafts are non-posting, but the delete is physical (lines, taxes, header) with no tombstone... |
| `commercial.document.draft` | OFFER | `ar.draft_invoice`, `ap.draft_bill` | IN-5, OUT-2, DOC-4 | slice 1 tool ar.draft_invoice / ap.draft_bill: a draft, nothing posts |
| `commercial.document.fulfill` | ALWAYS |  | SALE-9 | With stock lines it issues stock and posts COGS... |
| `commercial.document.issue` | ALWAYS |  | IN-9 | Compensable (void or credit note) but customer-binding and tax-relevant: it burns a gap-free... |
| `commercial.document.update` | PLANNED |  | IN-6, IN-8 | Draft-only, non-posting, overwritable by another update... |
| `commercial.document.void` | ALWAYS |  | IN-16 | The code itself calls void an irreversible posting op... |
| `commercial.document_series.upsert` | EXCLUDE |  | TAX-14 | Fiscal numbering configuration, and requires_approval toggles the issue approval gate, so... |
| `commercial.party.bulk_update` | ALWAYS |  | CUST-7, VEN-3 | One patch (status, roles, terms, tax treatment) over up to 500 parties... |
| `commercial.party.create` | OFFER | `party.create` | IN-7, OUT-4, EXP-2, CUST-2, VEN-2 | tool party.create: adds a customer or vendor (never PAYEE), always held for a person |
| `commercial.party.import_rows` | ALWAYS |  | CUST-6, VEN-3 | Creates and updates many parties from a file in one transaction... |
| `commercial.party.merge` | ALWAYS |  | CUST-8, VEN-3 | Folds one party into another via an alias; no unmerge... |
| `commercial.party.update` | ALWAYS |  | CUST-4, CUST-5, VEN-3 | Can change REMIT_TO addresses, contact channels and tax identities, which is where... |
| `commercial.terms.upsert` | ALWAYS |  | TAX-14, CUST-9 | Overwrites a terms code in place, rebasing due dates and discounts for later drafts that... |
| `consolidation.elimination_rule.create` | ALWAYS |  | GRP-3 | Accounting configuration. The rule lands DRAFT and cannot fire until a different principal... |
| `consolidation.elimination_rule.retire` | ALWAYS |  | GRP-3 | Changes consolidation output going forward... |
| `consolidation.elimination_rule.review` | EXCLUDE PERSON-ONLY |  | GRP-3 | A trigger only requires created_by differ from reviewed_by. A model is a different principal fro... |
| `consolidation.group.activate` | ALWAYS |  | GRP-3 | Arms consolidation runs. The boundary table lists no capability (A:233) but the handler... |
| `consolidation.group.archive` | EXCLUDE |  | GRP-3 | Terminal state with no un-archive. The handler requires entity:manage although A:234 lists none. |
| `consolidation.group.create` | ALWAYS |  | GRP-3 | Accounting structure: reporting currency, FX rate version and rounding account... |
| `consolidation.mapping.put` | ALWAYS |  | GRP-3 | Changes how every source line is translated into consolidated numbers... |
| `consolidation.mapping.retire` | ALWAYS |  | GRP-3 | Unmapped accounts make runs INCOMPLETE with disclosed blockers. Reversible by put. |
| `consolidation.member.add` | EXCLUDE |  | GRP-3 | Changes access: it lets the group entity read another entity's ledger, and the grant is... |
| `consolidation.member.remove` | ALWAYS |  | GRP-3 | Reduces access, which is the safe direction, but it removes an entity from future... |
| `consolidation.member.update` | ALWAYS |  | GRP-3 | Changes which entities and periods consolidate. Edit-only and reversible by editing back. |
| `consolidation.run.execute` | PLANNED |  | GRP-3 | The module header says it never touches subsidiary ledgers and writes only cons_* tables... |
| `controls.alerts.acknowledge` | ALWAYS |  | AUD-7 | Silencing a control is control evasion, so a person must approve it, but 'this is a known false... |
| `controls.definitions.register` | EXCLUDE |  | AUD-7 | RegisterSpec carries enabled and required, so it can switch a required control off... |
| `controls.evaluate` | ALWAYS |  | AUD-7 | needs an administrative capability; review-only |
| `controls.seed` | EXCLUDE |  | AUD-7 | Docs call re-seeding a no-op, but seed_defaults calls register for each builtin, and register... |
| `core.accounts.upsert` | ALWAYS |  | ACC-2 | Accounting configuration. The upsert silently overwrites name and type of an existing number... |
| `corrections.credit.apply` | ALWAYS |  | SALE-13 | Subledger allocation only, constrained by party, currency, book, open item and residual checks... |
| `corrections.credit.unwind` | ALWAYS |  | SALE-13 | Reopens customer debts and terminalizes the settlement (REVERSED)... |
| `corrections.payment.correct` | ALWAYS |  | SALE-13 | A reversal journal plus a new money record, moving cash across parties or funding accounts... |
| `corrections.payment.reverse` | ALWAYS |  | IN-15 | Terminal by design (already_terminal, linked refunds and chargebacks cannot be reversed)... |
| `corrections.refund.apply` | ALWAYS |  | SALE-13 | Books cash out to a customer; refund and chargeback records are terminal (cannot be reversed by... |
| `document_delivery.dispatch` | ALWAYS |  | IN-21 | Sends to an outside party and cannot be recalled... |
| `document_delivery.requeue` | ALWAYS |  | IN-21 | A retry of an external email under the same snapshot and provider key... |
| `evidence.append_version` | ALWAYS |  | DOC-9 | Unlike register, append does not check media_object_id against the checksum, so a model could a... |
| `evidence.extract` | PLANNED |  | DOC-1 | Produces only an extraction-run record that still needs human review... |
| `evidence.inbound.route.rotate` | EXCLUDE PERSON-ONLY |  | SET-6 | Mints a new email-in address and retires the old one... |
| `evidence.inbound.sender.add` | EXCLUDE PERSON-ONLY |  | SET-6 | Attests a sender whose mail becomes documents; a model must never widen who can write in. |
| `evidence.inbound.sender.remove` | EXCLUDE PERSON-ONLY |  | SET-6 | Changes which senders are trusted for email-in; the verified list is a person's control. |
| `evidence.link` | ALWAYS |  | DOC-9 | Edges are append-only with no unlink. link_kind APPROVED_BY ('a human/policy approval bound to... |
| `evidence.redact` | EXCLUDE |  | DOC-9 | One-way and trigger-enforced; it cannot be cleared. Held objects refuse, but the same model coul... |
| `evidence.register` | ALWAYS |  | DOC-1, BANK-3 | The locator is proven only when source_media_object_id is given. Otherwise bucket, key and check... |
| `evidence.set_hold` | ALWAYS |  | DOC-7 | Setting a hold is protective, but clearing it makes redaction possible... |
| `evidence.verify_link` | EXCLUDE |  | DOC-9 | It is an attestation: a model verifying a link it or another model asserted would be... |
| `expenses.card.clear` | ALWAYS |  | EXP-8 | One-way stamp: 'a cleared clearing never un-clears', so it can go stale if the underlying... |
| `expenses.claim.cancel` | ALWAYS |  | EXP-7 | Terminal (no un-cancel) and can discard an approved claim; no ledger effect... |
| `expenses.claim.decide` | EXCLUDE PERSON-ONLY |  | EXP-5 | Approval decision (ADR-0011 section 5); not matched by act_gate::excluded_reason today, so... |
| `expenses.claim.post` | ALWAYS |  | EXP-6 | Posts journals and creates employee and card payables... |
| `expenses.claim.register` | OFFER | `expenses.register_claim` | EXP-1 | tool expenses.register_claim: saves a draft claim with lines for an active employee... |
| `expenses.claim.resolve_duplicate` | EXCLUDE |  | EXP-8 | Review decision that overrides a duplicate-detection control (and post refuses suspect claims... |
| `expenses.claim.submit` | OFFER |  | EXP-1 | Creates commercial drafts plus an approval request; no journal... |
| `expenses.claim.sync` | PLANNED |  | EXP-8 | Derives a status stamp from existing payable allocations... |
| `expenses.claim.void` | ALWAYS |  | EXP-8 | Posts reversal journals and the VOID_ABSORB close cannot be reversed (allocation reversal... |
| `expenses.policy.activate` | EXCLUDE |  | EXP-8 | Accounting configuration switch (policy:manage) that changes which rates apply to all later... |
| `expenses.policy.upsert` | EXCLUDE |  | EXP-8 | Configuration that determines how much a rated claim line is worth (rate x quantity)... |
| `extensions.config.append` | EXCLUDE |  | TAX-13 | Changes tax and accounting configuration. Rows only take effect after review and activation... |
| `extensions.config.review` | EXCLUDE PERSON-ONLY |  | TAX-13 | It is the review gate that activation requires. A model must never review its own or another pa... |
| `extensions.packs.activate` | EXCLUDE |  | TAX-13 | Turns on tax and submission capabilities. Production activation of submission-class packs needs... |
| `extensions.packs.register` | EXCLUDE |  | TAX-13 | The manifest is free JSON and declares config rows and advertised capabilities. |
| `extensions.packs.suspend` | ALWAYS |  | TAX-13 | Safe-direction kill switch, but it removes tax or submission capabilities from the workspace... |
| `extraction.record` | ALWAYS |  | DOC-9 | Append-only. parser_name and model_name are free strings, so provenance is spoofable, and... |
| `extraction.review` | EXCLUDE PERSON-ONLY |  | DOC-3 | This is the human-in-the-loop control for extractions. It can happen once per run and is final... |
| `fx.allocation.reverse` | ALWAYS |  | TRE-7 | It is the compensating command for fx.unapplied.apply and the record commands, but it re-opens... |
| `fx.payment.record` | ALWAYS |  | TRE-7 | It records a payment made (not release), so it is not FLOOR... |
| `fx.rates.manual` | ALWAYS |  | TRE-7 | It is accounting configuration, append-only and superseded only by a newer version... |
| `fx.rates.publish` | EXCLUDE |  | TRE-7 | It is a feed-operator action gated by policy:manage... |
| `fx.receipt.record` | ALWAYS |  | TRE-7 | It posts functional-currency journals and clears AR with realized FX gain or loss at a resolved... |
| `fx.revaluation.reverse` | ALWAYS |  | TRE-7 | It is the compensating command, but the run flips to REVERSED permanently... |
| `fx.revaluation.run` | ALWAYS |  | TRE-7 | It is bulk and period-end, with a book-wide journal whose amount is computed server-side (not... |
| `fx.unapplied.apply` | ALWAYS |  | TRE-7 | It clears AR/AP items and recognises realized FX. Reversible with fx.allocation.reverse... |
| `intercompany.counterpart.accept` | EXCLUDE PERSON-ONLY |  | GRP-4 | Posts a real journal on the receiving entity and consumes the approval that person decided... |
| `intercompany.counterpart.reject` | EXCLUDE PERSON-ONLY |  | GRP-4 | Records the saga consequence of a person's decision and sends a cross-entity event... |
| `intercompany.operation.commit` | ALWAYS |  | GRP-4 | A real journal, plus a cross-entity event that creates an acceptance approval on the... |
| `intercompany.operation.compensate` | ALWAYS |  | GRP-4 | Posts a real mirror journal. Requires a different actor than the preparer... |
| `intercompany.operation.compensation_required` | ALWAYS |  | GRP-4 | Moves the saga into the recovery path that gates compensate... |
| `intercompany.operation.prepare` | ALWAYS |  | GRP-4 | No ledger effect, but it fixes counterpart and amount for a cross-entity transfer and no cancel... |
| `intercompany.operation.reconcile` | ALWAYS |  | GRP-4 | Bookkeeping that closes the saga: state moves to RECONCILED, an event goes to the counterpart... |
| `inventory.adjust` | ALWAYS |  | INV-6 | Writes stock up or down against a free-choice offset account (shrink expense, landed-cost... |
| `inventory.costing_policy.set` | EXCLUDE |  | INV-10 | Declares an accounting policy that every later movement stamps and folds under... |
| `inventory.issue` | ALWAYS |  | INV-13 | Posts COGS, or takes customer-returned goods back at the layer's average, at a value derived at... |
| `inventory.item.create` | ALWAYS |  | ITEM-3 | Binds the three ledger accounts every later movement for the item posts against (accounting... |
| `inventory.item.update` | ALWAYS |  | ITEM-4 | Re-pointing accounts changes where all future movements post... |
| `inventory.location.create` | ALWAYS |  | INV-9 | No money and no ledger effect, but no deactivate command exists... |
| `inventory.receipt` | ALWAYS |  | INV-3 | Posts a ledger journal and folds a weighted-average layer in one transaction... |
| `inventory.replenishment.set` | EXCLUDE |  | INV-7 | Sets the thresholds the AI drafts reorders against, so a model cannot change its own trigger... |
| `inventory.reservation.release` | PLANNED |  | INV-13 | No ledger and no money. Compensable by a new reserve (which can fail if the stock was meanwhile... |
| `inventory.reserve` | PLANNED |  | INV-13 | No ledger and no money; only moves qty_reserved and appends a reservation event... |
| `inventory.source_document.register` | ALWAYS |  | INV-13 | No ledger posting and money is informational only (line unit_cost)... |
| `inventory.transfer.cancel` | PLANNED |  | INV-5 | Compensating command for dispatch. Terminal for that transfer, but the stock can be dispatched... |
| `inventory.transfer.dispatch` | PLANNED |  | INV-4 | Same-entity asset move, no journal (transfers.rs doc)... |
| `inventory.transfer.receive` | ALWAYS |  | INV-5 | Asserts physical arrival and changes the destination weighted average. There is no un-receive... |
| `inventory.warehouse.create` | ALWAYS |  | INV-9 | No money or ledger effect, but a warehouse can only be deactivated once empty and never... |
| `inventory.warehouse.deactivate` | ALWAYS |  | INV-9 | Terminal; there is no reactivate command, so a person decides. |
| `journal.post` | GATE_NATIVE | `submit_journal_entry`, `post_taxed_entry` | ACC-4 | journal writes already go through act_gate::submit_journal |
| `journal.reverse` | EXCLUDE |  | ACC-7 | A person's undo, not a model decision; it mirrors one posted journal. Not offered this phase. |
| `migration.activate` | EXCLUDE |  | SET-11 | Operator plane: needs the migration:operate scope, which owner scopes do not include... |
| `migration.approve` | EXCLUDE |  | SET-11 | Operator plane (migration:operate scope,. It is an approval decision. |
| `migration.backup` | EXCLUDE |  | SET-11 | Operator plane (migration:operate scope,. |
| `migration.expand` | EXCLUDE |  | SET-11 | Operator plane (migration:operate scope,. Provisions a service principal and membership. |
| `migration.external_scan` | EXCLUDE |  | SET-11 | Operator plane (migration:operate scope,. Read-like report but it is an operator step. |
| `migration.open` | EXCLUDE |  | SET-11 | Operator plane (migration:operate scope,. ADR-0010 hard cutover is a person-run program. |
| `migration.postcheck` | EXCLUDE |  | SET-11 | Operator plane (migration:operate scope,. |
| `migration.preflight` | EXCLUDE |  | SET-11 | Operator plane (migration:operate scope,. accept_review is an operator acknowledgement. |
| `migration.quiesce` | EXCLUDE |  | SET-11 | Operator plane (migration:operate scope,. Blocks all financial writes for the entity and flags... |
| `migration.rehearse_restore` | EXCLUDE |  | SET-11 | Operator plane (migration:operate scope,. |
| `migration.resume` | EXCLUDE |  | SET-11 | Operator plane (migration:operate scope,. |
| `migration.rollback` | EXCLUDE |  | SET-11 | Operator plane (migration:operate scope,. It is the compensating command for the pre-activation... |
| `migration.status` | PLANNED |  | SET-11 | The only migration op with no operator gate. Not currently a read tool. Low value to a model... |
| `migration.verify` | EXCLUDE |  | SET-11 | Operator plane (migration:operate scope,. |
| `payables.allocation.apply` | ALWAYS |  | PAY-9 | Reduces what is owed. The payment variant lazily creates a settlement from the caller's... |
| `payables.allocation.reverse` | ALWAYS |  | OUT-12 | It is the undo primitive for apply and write_off (ADR-0011 section 6 undo = recorded... |
| `payables.bill.cancel` | ALWAYS |  | OUT-9 | Terminal: no un-cancel command exists, and re-registering the same header just converges onto... |
| `payables.bill.decide` | EXCLUDE PERSON-ONLY |  | TASK-3, OUT-7 | This is an approval decision. ADR-0011 section 5 says an AI-originated call can never decide an... |
| `payables.bill.post` | ALWAYS |  | OUT-8 | Posts a journal and creates a liability. It only runs on an APPROVED bill whose approval was... |
| `payables.bill.register` | OFFER | `payables.register_bill` | OUT-2, OUT-3, DOC-4 | tool payables.register_bill: records an existing draft bill as received... |
| `payables.bill.resolve_duplicate` | EXCLUDE |  | OUT-10 | A review decision that overrides a system control (LEGITIMATE lets a flagged bill continue to... |
| `payables.bill.submit` | OFFER |  | OUT-6 | Requests an approval, executes nothing financial... |
| `payables.open_item.close` | ALWAYS |  | OUT-12 | The voided-origin branch is irreversible (allocation reversal refuses VOID_ABSORB and voided... |
| `payables.open_item.hold` | OFFER |  | OUT-12 | A protective brake that only blocks payment and creates a WorkItem. No ledger or money effect... |
| `payables.open_item.materialize` | EXCLUDE |  | OUT-12 | Repair/convergence hook for out-of-band issues... |
| `payables.open_item.release_hold` | ALWAYS |  | OUT-12 | Removing a hold (possibly set by a person for fraud or dispute review) relaxes a control and... |
| `payables.open_item.write_off` | ALWAYS |  | OUT-12 | Books income and extinguishes a liability... |
| `payments.allocation.reverse` | ALWAYS |  | PAY-9 | Same compensating role as receivables.allocation.reverse, plus a journal reclass for... |
| `payments.approve` | EXCLUDE PERSON-ONLY |  | PAY-4 | This is an approval decision (approval::decide) and ADR-0011 s5 forbids an AI-originated call... |
| `payments.chargeback.record` | ALWAYS |  | PAY-9 | Money-out record against a customer receipt... |
| `payments.payment.record` | EXCLUDE | `sme.preview_record_payment` (preview) | PAY-8 | Records that money left the bank; it does not dispatch a payment, but the journal credits cash... |
| `payments.prepare` | ALWAYS |  | PAY-2 | Moves no money and posts nothing, but pins a payee and funding account and puts an approval... |
| `payments.receipt.record` | EXCLUDE | `sme.preview_record_receipt` (preview) | IN-13 | Asserts that cash arrived and clears receivables... |
| `payments.refund.record` | ALWAYS |  | PAY-9 | Books cash out, gated by the original settlement's residual... |
| `payments.release` | FLOOR |  | PAY-5 | releasing a payment always needs a person (ADR-0011) |
| `payments.unapplied.apply` | ALWAYS |  | PAY-9 | Reclass of cash already recorded, with no new cash movement... |
| `procurement.budget.close` | EXCLUDE |  | PUR-14 | Budget configuration (policy:manage). No reopen command exists (budget_already_closed on... |
| `procurement.budget.create` | EXCLUDE |  | PUR-14 | Configuration that defines the spending limit the agent itself would draw against... |
| `procurement.match.apply` | ALWAYS |  | PUR-9 | In-tolerance matches apply without an approval step, and matcher.apply calls... |
| `procurement.match.decide` | EXCLUDE PERSON-ONLY |  | PUR-10 | Approval decision that resolves a tolerance breach... |
| `procurement.match.policy.set` | EXCLUDE |  | PUR-14 | Accounting/control configuration (policy:manage)... |
| `procurement.match.receive` | ALWAYS |  | PUR-8 | Posts a journal and creates inventory movements, and the credit account is a caller-supplied... |
| `procurement.po.cancel` | ALWAYS |  | PUR-5 | Terminal and releases budget commitments a person approved; there is no reopen... |
| `procurement.po.create` | OFFER | `procurement.create_order` | PUR-2 | tool procurement.create_order: draft PO to an active vendor, no budget, never submitted, held... |
| `procurement.po.decide` | EXCLUDE PERSON-ONLY |  | PUR-4 | An approval decision (ADR-0011 section 5), not matched by act_gate::excluded_reason... |
| `procurement.po.mark_billed` | EXCLUDE |  | PUR-14 | A downstream hook that procurement.match.apply already calls... |
| `procurement.po.mark_paid` | EXCLUDE |  | PUR-14 | Asserts payment on the commitment ledger with no payment record behind it, and nothing in the... |
| `procurement.po.retry_commit` | PLANNED |  | PUR-13 | Runs under an approval a person already gave; hard budgets still refuse without headroom... |
| `procurement.po.submit` | OFFER |  | PUR-3 | Approval request only; budget commitment happens only when a person approves... |
| `procurement.receipt.decide_tolerance` | EXCLUDE PERSON-ONLY |  | PUR-14 | Approval decision that raises over-receipt ceilings... |
| `procurement.receipt.receive` | ALWAYS |  | PUR-7 | Attests a physical arrival or return and posts the stock and GRNI journals in one step, so a... |
| `procurement.receipt.record` | ALWAYS |  | PUR-14 | Attests a physical-world fact that accrues value (committed to accrued) and enables... |
| `procurement.requisition.cancel` | ALWAYS |  | PUR-13 | Terminal; no reopen command. Releases a reservation someone approved. |
| `procurement.requisition.convert` | ALWAYS |  | PUR-13 | Consumes the requisition (terminal CONVERTED) and lets the caller choose vendor and unit prices... |
| `procurement.requisition.create` | OFFER | `procurement.create_requisition` | PUR-12, MOB-5 | tool procurement.create_requisition: draft requisition, no budget, never submitted, held for a... |
| `procurement.requisition.decide` | EXCLUDE PERSON-ONLY |  | PUR-13 | An approval decision (ADR-0011 section 5) that also reserves budget... |
| `procurement.requisition.retry_reserve` | PLANNED |  | PUR-13 | Executes a decision a person already made... |
| `procurement.requisition.submit` | OFFER |  | PUR-13 | Approval request only; the reservation happens only after a person decides... |
| `projects.allocation.run` | ALWAYS |  | PROJ-4 | Writes allocation rows with no ledger posting, and nothing else in the repo reads... |
| `projects.budget.close` | ALWAYS |  | PROJ-4 | Terminal: there is no reopen command, and a closed budget refuses every non-RELEASE transition... |
| `projects.budget.create` | ALWAYS |  | PROJ-4 | Sets a spend-control limit and its enforcement strength (ADVISORY never blocks)... |
| `projects.commitment.cancel` | PLANNED |  | PROJ-4 | Only DRAFT or SUBMITTED are cancellable (commitment_not_cancellable otherwise), so no budget... |
| `projects.commitment.commit` | ALWAYS |  | PROJ-4 | This is the approval step (bill:approve) and the lane has no separation-of-duties check, so one... |
| `projects.commitment.consume` | ALWAYS |  | PROJ-4 | bill:approve money-amount action. No unaccrue command is wired (budgets::unaccrue is never... |
| `projects.commitment.create` | PLANNED |  | PROJ-4 | Unposted DRAFT with no budget draw yet; compensable by commitment.cancel (DRAFT or SUBMITTED)... |
| `projects.commitment.release` | ALWAYS |  | PROJ-4 | Frees budget headroom, which weakens a spend control... |
| `projects.commitment.submit` | PLANNED |  | PROJ-4 | State change only, no budget draw; compensable by cancel while SUBMITTED... |
| `projects.cost.create` | PLANNED |  | PROJ-4 | Unapproved RECORDED entry; compensable by cost.transition CANCEL. No ledger... |
| `projects.cost.transition` | ALWAYS |  | PROJ-4 | Only legal from RECORDED, so APPROVE cannot be undone (an APPROVED entry cannot be cancelled)... |
| `projects.cost_center.create` | ALWAYS |  | PROJ-4 | policy:manage configuration master data with no deactivate or retire command in the OPS list... |
| `projects.driver.create` | ALWAYS |  | PROJ-4 | Defines how cost pools are split. Compensable by driver.retire. policy:manage... |
| `projects.driver.retire` | ALWAYS |  | PROJ-4 | Terminal; runs against a retired driver fail (driver_not_active). policy:manage. |
| `projects.entry.mark_billed` | EXCLUDE |  | PROJ-4 | Write-once and the billed_ref is free text never checked against an invoice... |
| `projects.milestone.create` | ALWAYS |  | PROJ-4 | Compensable by milestone.transition CANCEL, but gated on policy:manage, an administrative... |
| `projects.milestone.transition` | ALWAYS |  | PROJ-4 | Both transitions are terminal. REACH asserts a delivery fact. policy:manage. |
| `projects.pnl` | PLANNED |  | PROJ-4 | Read-only aggregate. Not currently offered as a read tool: capabilities.rs domains are ledger... |
| `projects.pnl.worker` | EXCLUDE |  | PROJ-4 | Read-only but exposes individual worker ids, hours and priced value... |
| `projects.project.create` | ALWAYS |  | PROJ-4 | Writes accounting dimension values and a dimension set used to tag ledger lines, sets privacy... |
| `projects.project.transition` | ALWAYS |  | PROJ-4 | HOLD and RESUME are reversible, but CLOSE and CANCEL are terminal (terminal projects reject new... |
| `projects.rate_profile.create` | ALWAYS |  | PROJ-4 | Billing price-list configuration; compensable only by rate_profile.retire (terminal)... |
| `projects.rate_profile.retire` | ALWAYS |  | PROJ-4 | Terminal, no reactivation. Existing APPROVED versions still resolve for their windows... |
| `projects.rate_version.create` | ALWAYS |  | PROJ-4 | A proposal only: a DRAFT version prices nothing until APPROVED, and a DRAFT can be retired... |
| `projects.rate_version.transition` | EXCLUDE |  | PROJ-4 | APPROVE activates the price list that time entries price against and stamps approved_by_id with... |
| `projects.recurring.add_version` | ALWAYS |  | PROJ-4 | Sets the amounts that future invoices or bills generate at. Append-only... |
| `projects.recurring.cancel` | ALWAYS |  | PROJ-4 | Terminal; stops future billing. policy:manage. |
| `projects.recurring.create` | ALWAYS |  | PROJ-4 | A standing instruction that keeps generating drafts or approval requests each period (scheduler... |
| `projects.recurring.generate` | ALWAYS |  | PROJ-4 | Output is a draft or approval request, not a posting, and a draft can be discarded via... |
| `projects.recurring.renew` | ALWAYS |  | PROJ-4 | Extends future billing commitments and consumes the bounded renewals counter; not undoable... |
| `projects.recurring.repair` | ALWAYS |  | PROJ-4 | Idempotent retry of a failed job (retried = safe), lowest risk of the recurring group... |
| `projects.recurring.scan` | EXCLUDE |  | PROJ-4 | Bulk, tenant-wide, scheduler-owned operation (invoked by jobs/ that fans out draft invoices and... |
| `projects.recurring.transition` | ALWAYS |  | PROJ-4 | SUSPEND and RESUME are reversible and COMPLETE is terminal... |
| `projects.recurring.usage` | ALWAYS |  | PROJ-4 | Drives the next metered invoice amount (sum of usage x unit_price)... |
| `projects.time.create` | PLANNED |  | PROJ-4 | Hours only, priced columns provably NULL until a separate priced step... |
| `projects.time.price` | ALWAYS |  | PROJ-4 | The price snapshot is write-once and a guard trigger blocks re-pricing, so it cannot be... |
| `projects.time.transition` | ALWAYS |  | PROJ-4 | APPROVE is the bill:approve gate that lets an entry be priced and billed... |
| `projects.wip.evaluate` | PLANNED |  | PROJ-4 | A labeled computation row with no ledger effect (wip.rs header: neither row is a ledger... |
| `projects.wip.recognize` | ALWAYS |  | PROJ-4 | Label row only, no journal, and bound to an approval a person already decided, so risk is low... |
| `projects.wip.recognize.request` | PLANNED |  | PROJ-4 | Creates an approval request for a person (approver capability journal:adjust, quorum 1)... |
| `projects.wip_policy.create` | EXCLUDE |  | PROJ-4 | Declares the valuation method WIP evaluations resolve against: accounting policy, left to a... |
| `projects.wip_policy.retire` | EXCLUDE |  | PROJ-4 | Accounting-policy change, terminal. |
| `psp.connection.activate` | EXCLUDE |  | PAY-10 | Opens the money-out rail and is an approver decision. Same... |
| `psp.connection.open` | EXCLUDE |  | PAY-10 | Payment-rail configuration whose payload carries a webhook secret, so a secret would travel... |
| `psp.connection.request_activation` | EXCLUDE |  | PAY-10 | No model use case. It belongs to the payment-rail setup flow that a person drives end to end. |
| `psp.dispatch.attest` | EXCLUDE |  | PAY-10 | Asserts an external bank fact and books a payment record from it using the dispatch's own... |
| `psp.dispatch.reconcile` | ALWAYS |  | PAY-10 | Resolves exactly once and books a payment record, which is money-out accounting... |
| `psp.dispatch.submit` | EXCLUDE |  | PAY-10 | floor candidate or config/approval op; excluded until ADR-0011 is amended |
| `psp.settlement.land` | ALWAYS |  | PAY-10 | Nothing posts directly; lines become reconciliation-visible bank lines deduped on provider:{ref}... |
| `psp.settlement.pull` | PLANNED |  | PAY-10 | Staging only, deduped on report id and provider_ref. Same caveat: the connector is the sandbox... |
| `psp.webhook.receive` | EXCLUDE |  | PAY-10 | Machine ingestion path. The signature uses the connection's webhook secret, which a model must... |
| `receivables.allocation.apply` | EXCLUDE |  | PAY-9 | floor candidate or config/approval op; excluded until ADR-0011 is amended |
| `receivables.allocation.reverse` | ALWAYS |  | SALE-13 | This is the compensating command the rest of the lane relies on, and it can post a journal... |
| `receivables.open_item.close` | PLANNED |  | SALE-13 | Lifecycle housekeeping with no journal. Live documents can only close at zero residual with no... |
| `receivables.open_item.dispute` | OFFER | `ar.dispute_item` | IN-19 | slice 1 tool ar.dispute_item: flags an item, nothing posts |
| `receivables.open_item.materialize` | EXCLUDE |  | SALE-13 | No journal and no new economic fact: it derives rows from a document already issued and posted... |
| `receivables.open_item.promise` | OFFER |  | SALE-13 | Informational collections annotation that never blocks or moves money... |
| `receivables.open_item.resolve_dispute` | ALWAYS |  | SALE-13 | Judgement call that dismisses a collections task (possibly raised by a person) and unblocks... |
| `receivables.open_item.write_off` | ALWAYS |  | SALE-13 | Converts a customer debt into expense: a posted journal and an accounting judgement, always... |
| `receivables.quote.convert` | ALWAYS |  | SALE-11 | Non-posting, so low risk, but not cleanly compensable: ar_document_conversions is append-only... |
| `recon.adjustment.record` | ALWAYS |  | BANK-12 | It posts a journal for the bank line's full absolute amount against a model-chosen counterpart... |
| `recon.candidates.generate` | OFFER |  | BANK-6, MOB-4 | It writes only proposals and session membership, with no money or ledger effect, and commit... |
| `recon.line.ignore` | ALWAYS |  | BANK-9 | A trigger allows PENDING to IGNORED but never back, and no un-ignore command exists... |
| `recon.line.park` | ALWAYS |  | BANK-9 | It is the safest disposition because a person adjudicates later... |
| `recon.match.commit` | ALWAYS |  | BANK-7 | It posts journals and settles AR/AP in one transaction... |
| `recon.match.confirm` | EXCLUDE | `sme.preview_confirm_match` (preview) | BANK-7 | State change only. A confirmed match can still be rejected, and nothing posts until commit... |
| `recon.match.reject` | PLANNED |  | BANK-8 | Pre-commit, with no money or ledger effect... |
| `recon.match.reverse` | ALWAYS |  | BANK-12 | It is a compensating command that posts reversal journals and re-opens AR/AP items... |
| `recon.session.close` | ALWAYS |  | BANK-10, MOB-4 | Terminal: every other recon command demands an OPEN session, so after close no reverse, ignore... |
| `recon.session.open` | ALWAYS |  | BANK-5, MOB-4 | It asserts statement balances, and they gate close... |
| `revenue.billing.execute` | ALWAYS |  | SALE-12 | Posts a journal from a pre-scheduled row (amount not chosen by the caller, idempotent per... |
| `revenue.contract.activate` | ALWAYS |  | SALE-12 | The go-live switch for automated posting (schedule scan and the worker then post journals)... |
| `revenue.contract.cancel` | ALWAYS |  | SALE-12 | Terminal (CANCELLED), and bounded to zero position so it posts nothing, but it discards the... |
| `revenue.contract.complete` | ALWAYS |  | SALE-12 | Terminal lifecycle change requiring policy:manage... |
| `revenue.contract.create` | ALWAYS |  | SALE-12 | Nothing posts until activation, and cancel compensates at zero position, so it is proposable... |
| `revenue.contract.modify` | EXCLUDE |  | SALE-12 | Changes the accounting terms of a live contract, including posting accounts, and can schedule a... |
| `revenue.contract.position` | PLANNED |  | SALE-12 | Read-shaped (writes a command receipt only)... |
| `revenue.credit.issue` | ALWAYS |  | SALE-12 | Posts a journal with a model-chosen amount and has no inverse command (the billing event is not... |
| `revenue.recognition.execute` | ALWAYS |  | SALE-12 | Recognizes revenue (a financial-statement judgement) from a pre-scheduled amount, idempotent... |
| `revenue.schedule.scan` | EXCLUDE |  | SALE-12 | Gate bypass vector: with enqueue=true it creates jobs that the worker runs later under... |
| `sales.delivery.record` | ALWAYS |  | SALE-6 | Issues stock to a customer and posts cost of goods sold... |
| `sales.delivery.return` | ALWAYS |  | SALE-7 | Brings delivered stock back at its issued value and reverses cost of goods sold... |
| `sales.order.cancel` | ALWAYS |  | SALE-10 | Ends a commitment to a customer and frees its reserved stock. There is no reopen command. |
| `sales.order.close` | ALWAYS |  | SALE-10 | Closes an order short and cancels what was not delivered. Terminal. |
| `sales.order.confirm` | ALWAYS |  | SALE-4 | Commits to a customer: numbers the order and can earmark stock. Nothing is posted. |
| `sales.order.create` | OFFER | `sales.create_order` | SALE-2 | tool sales.create_order: draft order for a customer... |
| `sales.order.invoice` | OFFER |  | SALE-8 | Drafts an invoice for what was delivered with no ledger effect; not offered this phase. |
| `sales.order.update` | PLANNED |  | SALE-3 | Edits a draft with no ledger effect; not offered this phase. |
| `simulation.scenario.apply` | EXCLUDE |  | AUD-8 | floor candidate or config/approval op; excluded until ADR-0011 is amended |
| `simulation.scenario.open` | PLANNED |  | AUD-8 | Isolated by type, registration and storage guard triggers... |
| `simulation.scenario.post` | PLANNED |  | AUD-8 | Runs the real posting validator but cannot write real financial tables: the guard trigger... |
| `simulation.scenario.run` | PLANNED |  | AUD-8 | Row and time caps park a breaching run instead of running unbounded... |
| `tax.gst.draft.save` | ALWAYS |  | TAX-1 | review-only: never allowed without a person |
| `tax.profile.save` | EXCLUDE |  | TAX-7, TAX-8 | floor candidate or config/approval op; excluded until ADR-0011 is amended |
| `tax.registration.disable` | EXCLUDE |  | TAX-9 |  |
| `tax.registration.enable` | EXCLUDE |  | TAX-9 |  |
| `tax.registration.upgrade` | EXCLUDE |  | TAX-9 |  |
| `temporal.snapshot.capture` | PLANNED |  | AUD-8 | Writes a read-side artifact only (manifest row, receipt, audit), never a domain mutation, and... |
| `treasury.assumptions.register` | ALWAYS |  | TRE-6 | It has no ledger effect, but it feeds forecast figures, and the model could fabricate a... |
| `treasury.assumptions.withdraw` | ALWAYS |  | TRE-6 | Append-only, with no ledger effect, but it is policy:manage-gated like register and removes a... |
| `treasury.cash_accounts.declare` | ALWAYS |  | TRE-6 | It changes treasury configuration: which chart accounts count as cash and how much is... |
| `treasury.forecast.run` | PLANNED |  | TRE-6 | It is a derived, deterministic artifact with no ledger or money effect... |
| `treasury.scenario.evaluate` | PLANNED |  | TRE-6 | It is a what-if over recorded inputs and is never blended into the projection... |
| `treasury.suggestions.apply` | ALWAYS |  | TRE-6 | It is the money-out pipeline entry: after the confirmed-cash cover check it calls... |
| `treasury.suggestions.propose` | ALWAYS |  | TRE-6 | It is DRAFT only, but it pins a payee beneficiary, a party and a funding account for AP items... |
| `workflow.approval.decide` | EXCLUDE PERSON-ONLY |  | TASK-2, CLOSE-5 | Already excluded by the gate. Eligibility is only the approval's own approver_spec, and the def... |
| `workflow.approval.request` | EXCLUDE PERSON-ONLY |  | AI-10 | This is the gate's own staging step (grounding::propose), not a model tool... |
| `workflow.approval.revoke` | EXCLUDE PERSON-ONLY |  | AI-10 | Moves authority in the safe direction, but it can cancel a decision a person already made... |
| `workflow.approvals.expire_overdue` | EXCLUDE PERSON-ONLY |  | AI-10 | System housekeeping with no user intent for a model to serve... |
| `workflow.dead_letter.resolve` | EXCLUDE PERSON-ONLY |  | AUD-4 | No capability gate at all (A:939). It marks a failed external effect resolved without redriving... |
| `workflow.execute` | EXCLUDE PERSON-ONLY |  | AI-10 | It consumes approvals and evaluates policy from facts embedded in the caller's intent JSON. Th... |
| `workflow.inbox.mark_seen` | NOT_FOR_MODEL |  | HOME-10 | A person's own seen cursor; person-only, and an AI-originated call is refused by prefix. |
| `workflow.policy.activate` | EXCLUDE PERSON-ONLY |  | AI-4 | Excluded by prefix: policy sets and autonomy settings need a person. Changing the active set cha... |
| `workflow.policy.apply_preset` | EXCLUDE PERSON-ONLY |  | AI-3 | The model never edits its own autonomy; applying a preset is a person's decision... |
| `workflow.policy.evaluate` | EXCLUDE PERSON-ONLY |  | AI-4 | Excluded by prefix. Caller-supplied facts would let a model probe thresholds... |
| `workflow.policy.upsert_set` | EXCLUDE PERSON-ONLY |  | AI-4 | Excluded by prefix. default_effect can be ALLOW and rule conditions carry the amount... |
| `workflow.preview.create` | EXCLUDE PERSON-ONLY |  | AI-10 | policy_facts is caller-supplied and drives the recorded policy outcome, so a model could author... |
| `workflow.previews.expire_overdue` | EXCLUDE PERSON-ONLY |  | AI-10 | System housekeeping with no model-facing purpose... |
| `workflow.workitem.claim` | EXCLUDE PERSON-ONLY |  | AI-10 | No capability or scope check beyond entity scope. A lease on a review-queue item changes who ca... |
| `workflow.workitem.claim_next` | EXCLUDE PERSON-ONLY |  | AI-10 | Same gaps as claim, in bulk. It could lease every item in the approvals queue. |
| `workflow.workitem.create` | EXCLUDE PERSON-ONLY |  | AI-10 | available_actions is only size-bounded, yet the UI renders it as one-click actions with... |
| `workflow.workitem.transition` | EXCLUDE PERSON-ONLY |  | AI-10 | No capability check. A model could snooze, block, supersede or resolve the approvals-queue item... |
| `workflow.workitems.sync_dead_letters` | EXCLUDE PERSON-ONLY |  | AI-10 | Worker projector. Nothing for a model to decide. |

## Appendix B. Every REST read

`GET /api/v2/finance/reads/<domain>/<name>`. "Screens" lists the feature rows above that use the read; "no screen" means no web, mobile or api-client code calls it, so the agent via `app_read` is its only consumer. † = not in the `app_read` registry; ‡ = denied to the agent.

| Read | `app_read` name | Screens |
|---|---|---|
| `assets/current_version` | `assets.current_version` | ASSET-1 |
| `assets/get_profile` | `assets.get_profile` | ASSET-2 |
| `assets/get_version` | `assets.get_version` | no screen |
| `assets/list_profiles` | `assets.list_profiles` | ASSET-2 |
| `assets/list_schedules` | `assets.list_schedules` | ASSET-1 |
| `banking/get_account` | `banking.get_account` | no screen |
| `banking/get_import` | `banking.get_import` ‡ (denied: BankImportRow carries content_bytes, the raw statement document) | no screen |
| `banking/list_accounts` | `banking.list_accounts` | BANK-1 |
| `banking/list_staged_rows` | `banking.list_staged_rows` | DOC-8, BANK-3 |
| `books/active_map_for` | `books.active_map_for` | no screen |
| `books/get_map` | `books.get_map` | no screen |
| `close/get_definition` | `close.get_definition` | no screen |
| `close/get_definition_by_code` | `close.get_definition_by_code` | no screen |
| `close/get_epoch` | `close.get_epoch` | no screen |
| `close/get_run` | `close.get_run` | CLOSE-1 |
| `close/list_checks` | `close.list_checks` | CLOSE-1 |
| `close/list_definitions` | `close.list_definitions` | CLOSE-1 |
| `close/snapshots_for_run` | `close.snapshots_for_run` | no screen |
| `commands/get_receipt` | `commands.get_receipt` | ACC-6, AUD-6 |
| `commands/list_audit_for_command` | `commands.list_audit_for_command` | ACC-6, AUD-6 |
| `commands/list_effects` | `commands.list_effects` | ACC-6, AUD-6 |
| `commands/read_receipt` | `commands.read_receipt` | CLOSE-8 |
| `commercial/current_revision` | `commercial.current_revision` | no screen |
| `commercial/find_party_duplicates` | `commercial.find_party_duplicates` | CUST-1, CUST-3, VEN-1 |
| `commercial/get_by_external_ref` | `commercial.get_by_external_ref` | no screen |
| `commercial/get_by_key` | `commercial.get_by_key` | no screen |
| `commercial/get_by_label` | `commercial.get_by_label` ‡ (denied: BeneficiaryDetail carries secret_ref (the bank-detail vault reference) and account_display) | no screen |
| `commercial/get_header` | `commercial.get_header` | IN-6, IN-9, IN-10, IN-11, OUT-5 |
| `commercial/get_item` | `commercial.get_item` | no screen |
| `commercial/get_item_by_id` | `commercial.get_item_by_id` | no screen |
| `commercial/get_party` | `commercial.get_party` | CUST-3, VEN-3 |
| `commercial/get_price` | `commercial.get_price` | no screen |
| `commercial/get_series` | `commercial.get_series` | TAX-14 |
| `commercial/get_uom` | `commercial.get_uom` | TAX-14 |
| `commercial/list_beneficiaries` | `commercial.list_beneficiaries` ‡ (denied: beneficiary bank account details (label, account_display) are the vault's public face) | PAY-2, VEN-4 |
| `commercial/list_catalog_items` | `commercial.list_catalog_items` | IN-5, ITEM-1, SALE-2 |
| `commercial/list_contacts` | `commercial.list_contacts` | IN-5, OUT-2, PAY-2, EXP-1, CUST-1, VEN-1 |
| `commercial/list_headers` | `commercial.list_headers` | IN-3 |
| `commercial/list_lines` | `commercial.list_lines` | IN-6, IN-9, IN-10 |
| `commercial/list_payment_terms` | `commercial.list_payment_terms` | TAX-14, CUST-9 |
| `commercial/load_journal_mirror` | `commercial.load_journal_mirror` | no screen |
| `commercial/load_tax_code` | `commercial.load_tax_code` | no screen |
| `commercial/preview_party_import` | `commercial.preview_party_import` | CUST-6 |
| `commercial/preview_totals` | `commercial.preview_totals` | IN-5, IN-8, IN-9, OUT-2 |
| `commercial/search_parties` | `commercial.search_parties` | IN-5, REP-6, REP-7 |
| `consolidation/current_head` | `consolidation.current_head` | no screen |
| `consolidation/drilldown_lines` | `consolidation.drilldown_lines` | no screen |
| `consolidation/get_group` | `consolidation.get_group` | GRP-1 |
| `consolidation/get_member` | `consolidation.get_member` | no screen |
| `consolidation/get_rule` | `consolidation.get_rule` | no screen |
| `consolidation/get_run` | `consolidation.get_run` | no screen |
| `consolidation/list_groups` | `consolidation.list_groups` | GRP-1 |
| `consolidation/list_mappings` | `consolidation.list_mappings` | no screen |
| `consolidation/list_members` | `consolidation.list_members` | GRP-1 |
| `consolidation/list_rules` | `consolidation.list_rules` | no screen |
| `consolidation/list_run_eliminations` | `consolidation.list_run_eliminations` | no screen |
| `consolidation/list_run_sources` | `consolidation.list_run_sources` | GRP-2 |
| `consolidation/list_runs` | `consolidation.list_runs` | GRP-2 |
| `consolidation/read_source` | `consolidation.read_source` | no screen |
| `context/active_primary_book` | `context.active_primary_book` | a screen helper (no row) |
| `context/get_book` | `context.get_book` | no screen |
| `context/get_book_by_code` | `context.get_book_by_code` | no screen |
| `context/get_entity_profile` | `context.get_entity_profile` | HOME-1, SET-1 |
| `context/get_fiscal_period` | `context.get_fiscal_period` | no screen |
| `controls/get_finding` | `controls.get_finding` | no screen |
| `controls/list_definitions` | `controls.list_definitions` | AUD-5 |
| `controls/list_evaluations` | `controls.list_evaluations` | AUD-5 |
| `controls/list_findings` | `controls.list_findings` | AUD-5 |
| `copilot/ai_activity` | `copilot.ai_activity` | AI-1 |
| `copilot/automation_jobs` | `copilot.automation_jobs` | AUTO-2 |
| `copilot/done_for_you` | `copilot.done_for_you` | HOME-4 |
| `copilot/get_automation` | `copilot.get_automation` | AUTO-2 |
| `copilot/get_eval_dataset` | `copilot.get_eval_dataset` | AUTO-6 |
| `copilot/get_eval_run` | `copilot.get_eval_run` | AUTO-6 |
| `copilot/list_automations` | `copilot.list_automations` | AUTO-1 |
| `copilot/list_my_memory_notes` | `copilot.list_my_memory_notes` | AI-7 |
| `copilot/preview_confirm_match` | `copilot.preview_confirm_match` ‡ (denied: internal tool-preview plumbing; leaks its tool name (Box::leak) on every call) | no screen |
| `copilot/preview_correct_document` | `copilot.preview_correct_document` ‡ (denied: internal tool-preview plumbing; leaks its tool name (Box::leak) on every call) | no screen |
| `copilot/preview_record` | `copilot.preview_record` ‡ (denied: internal tool-preview plumbing; leaks its tool name (Box::leak) on every call) | no screen |
| `copilot/statement` | `copilot.statement` ‡ (denied: internal tool plumbing; leaks its tool name (Box::leak) on every call) | no screen |
| `core/account` | `core.account` | ACC-3 |
| `core/accounts` | `core.accounts` | ACC-1 |
| `core/book` | `core.book` | a screen helper (no row) |
| `core/book_head` | `core.book_head` | a screen helper (no row) |
| `core/books` | `core.books` | a screen helper (no row) |
| `core/fiscal_periods` | `core.fiscal_periods` | CLOSE-1, CLOSE-7 |
| `core/fiscal_years` | `core.fiscal_years` | CLOSE-6 |
| `core/journals` | `core.journals` | ACC-5 |
| `core/search_accounts` | `core.search_accounts` | IN-13, OUT-2, BANK-2, ACC-1 |
| `evidence/extraction_status` | `evidence.extraction_status` | DOC-3 |
| `evidence/fetch_in_scope` | `evidence.fetch_in_scope` | no screen |
| `evidence/get_extraction_run` | `evidence.get_extraction_run` | DOC-3 |
| `evidence/get_object` | `evidence.get_object` | DOC-3, DOC-6 |
| `evidence/inbound_email` | `evidence.inbound_email` ‡ (denied: returns the workspace's inbound-email address, which embeds its routing token) | SET-6 |
| `evidence/list_extraction_runs` | `evidence.list_extraction_runs` | DOC-3, DOC-6 |
| `evidence/list_for_object` | `evidence.list_for_object` | a screen helper (no row) |
| `evidence/list_objects` | `evidence.list_objects` | DOC-2 |
| `evidence/list_versions` | `evidence.list_versions` | DOC-6 |
| `expenses/active_profile` | `expenses.active_profile` | EXP-1 |
| `expenses/get_claim` | `expenses.get_claim` | EXP-4 |
| `expenses/get_clearing` | `expenses.get_clearing` | no screen |
| `expenses/get_profile` | `expenses.get_profile` | no screen |
| `expenses/list_claims` | `expenses.list_claims` | EXP-3 |
| `expenses/list_lines` | `expenses.list_lines` | EXP-4 |
| `expenses/list_rates` | `expenses.list_rates` | EXP-1 |
| `expenses/list_receipts` | `expenses.list_receipts` | EXP-4 |
| `extensions/get_pack` | `extensions.get_pack` | TAX-10 |
| `extensions/list_activations` | `extensions.list_activations` | TAX-10 |
| `extensions/list_capabilities` | `extensions.list_capabilities` | no screen |
| `extensions/list_packs` | `extensions.list_packs` | TAX-10 |
| `fx/get_park_conversion` | `fx.get_park_conversion` | no screen |
| `fx/get_rate_in_version` | `fx.get_rate_in_version` | no screen |
| `fx/get_rate_version` | `fx.get_rate_version` | no screen |
| `fx/get_revaluation` | `fx.get_revaluation` | no screen |
| `fx/get_run` | `fx.get_run` | no screen |
| `fx/get_settle_conversion` | `fx.get_settle_conversion` | no screen |
| `fx/get_stored_rate` | `fx.get_stored_rate` | no screen |
| `fx/get_version` | `fx.get_version` | no screen |
| `fx/get_version_by_natural` | `fx.get_version_by_natural` | no screen |
| `fx/list_ap_items_for_reval` | `fx.list_ap_items_for_reval` | no screen |
| `fx/list_ar_items_for_reval` | `fx.list_ar_items_for_reval` | no screen |
| `fx/list_conversions_for_subject` | `fx.list_conversions_for_subject` | no screen |
| `fx/list_rates_in_version` | `fx.list_rates_in_version` | no screen |
| `fx/list_run_lines` | `fx.list_run_lines` | no screen |
| `integrations/get_artifact` | `integrations.get_artifact` ‡ (denied: RenderArtifact carries body, the rendered document bytes) | no screen |
| `integrations/get_artifact_by_identity` | `integrations.get_artifact_by_identity` ‡ (denied: RenderArtifact carries body, the rendered document bytes) | no screen |
| `integrations/get_connection_by_key` | `integrations.get_connection_by_key` ‡ (denied: ConnectionRow carries webhook_secret and webhook_verifier) | no screen |
| `integrations/get_dispatch_by_intent` | `integrations.get_dispatch_by_intent` | PAY-5, PAY-6 |
| `integrations/get_dispatch_by_provider_ref` | `integrations.get_dispatch_by_provider_ref` | no screen |
| `integrations/get_intent` | `integrations.get_intent` | no screen |
| `integrations/get_intent_by_dedupe` | `integrations.get_intent_by_dedupe` | no screen |
| `integrations/get_line_by_ref` | `integrations.get_line_by_ref` | no screen |
| `integrations/get_report` | `integrations.get_report` | no screen |
| `integrations/get_snapshot` | `integrations.get_snapshot` | no screen |
| `integrations/list_attempts` | `integrations.list_attempts` | no screen |
| `integrations/load_verified_snapshot` | `integrations.load_verified_snapshot` | no screen |
| `intercompany/get_operation` | `intercompany.get_operation` | no screen |
| `intercompany/list_operations` | `intercompany.list_operations` | no screen |
| `inventory/active_costing_policy` | `inventory.active_costing_policy` | INV-10 |
| `inventory/get_balance` | `inventory.get_balance` | INV-2 |
| `inventory/get_costing_policy` | `inventory.get_costing_policy` | no screen |
| `inventory/get_item` | `inventory.get_item` | INV-2 |
| `inventory/get_location` | `inventory.get_location` | no screen |
| `inventory/get_movement` | `inventory.get_movement` | no screen |
| `inventory/get_reservation` | `inventory.get_reservation` | no screen |
| `inventory/get_source_document` | `inventory.get_source_document` | no screen |
| `inventory/get_source_line` | `inventory.get_source_line` | no screen |
| `inventory/get_transfer` | `inventory.get_transfer` | no screen |
| `inventory/get_warehouse` | `inventory.get_warehouse` | no screen |
| `inventory/list_balances` | `inventory.list_balances` | INV-1 |
| `inventory/list_items` | `inventory.list_items` | INV-1 |
| `inventory/list_locations` | `inventory.list_locations` | INV-4, INV-9 |
| `inventory/list_movements` | `inventory.list_movements` | INV-1, INV-2 |
| `inventory/list_reservations` | `inventory.list_reservations` | INV-1 |
| `inventory/list_source_lines` | `inventory.list_source_lines` | no screen |
| `inventory/list_transfers` | `inventory.list_transfers` | INV-1 |
| `inventory/list_warehouses` | `inventory.list_warehouses` | INV-9 |
| `inventory/reorder_suggestions` | `inventory.reorder_suggestions` | INV-7, INV-8 |
| `inventory/stock_aging` | `inventory.stock_aging` | INV-11 |
| `inventory/stock_defaults` | `inventory.stock_defaults` | ITEM-3 |
| `inventory/turnaround` | `inventory.turnaround` | INV-12 |
| `jobs/list_open` | `jobs.list_open` | AUD-4 |
| `jobs/report_ambiguous` | `jobs.report_ambiguous` ‡ (denied: writes lease-fenced job state; not a read despite its GET route) | no screen |
| `migration/list_operations` | `migration.list_operations` | SET-11 |
| `payables/get_allocation` | `payables.get_allocation` | no screen |
| `payables/get_bill` | `payables.get_bill` | OUT-5, OUT-11 |
| `payables/get_bill_by_header` | `payables.get_bill_by_header` | no screen |
| `payables/get_bill_by_ref` | `payables.get_bill_by_ref` | no screen |
| `payables/get_open_item` | `payables.get_open_item` | OUT-5 |
| `payables/get_open_item_by_header` | `payables.get_open_item_by_header` | no screen |
| `payables/get_reversal_of` | `payables.get_reversal_of` | no screen |
| `payables/get_schedule` | `payables.get_schedule` | OUT-5, OUT-11 |
| `payables/get_settlement` | `payables.get_settlement` | no screen |
| `payables/list_allocations_for_item` | `payables.list_allocations_for_item` | no screen |
| `payables/list_allocations_for_settlement` | `payables.list_allocations_for_settlement` | PAY-6, PAY-7 |
| `payables/list_bill_events` | `payables.list_bill_events` | OUT-5 |
| `payables/list_bills` | `payables.list_bills` | OUT-1 |
| `payables/list_bills_by_ref` | `payables.list_bills_by_ref` | no screen |
| `payables/list_duplicate_candidates` | `payables.list_duplicate_candidates` | OUT-10 |
| `payables/list_item_events` | `payables.list_item_events` | no screen |
| `payables/list_open_items` | `payables.list_open_items` | PAY-1, PAY-2 |
| `payables/list_settlements_for_party` | `payables.list_settlements_for_party` | no screen |
| `payables/vendor_statement` | `payables.vendor_statement` | no screen |
| `posting/get_journal` | `posting.get_journal` | ACC-6 |
| `posting/journal_lines` | `posting.journal_lines` | ACC-6 |
| `procurement/get_budget` | `procurement.get_budget` | no screen |
| `procurement/get_match` | `procurement.get_match` | no screen |
| `procurement/get_po` | `procurement.get_po` | PUR-6 |
| `procurement/get_receipt` | `procurement.get_receipt` | PUR-6 |
| `procurement/get_requisition` | `procurement.get_requisition` | PUR-12 |
| `procurement/list_match_lines` | `procurement.list_match_lines` | PUR-9 |
| `procurement/list_matches` | `procurement.list_matches` | PUR-6, PUR-9 |
| `procurement/list_po_lines` | `procurement.list_po_lines` | OUT-3, PUR-6 |
| `procurement/list_po_receipts` | `procurement.list_po_receipts` | no screen |
| `procurement/list_pos` | `procurement.list_pos` | OUT-3, PUR-1 |
| `procurement/list_receipt_lines` | `procurement.list_receipt_lines` | PUR-6 |
| `procurement/list_receipts` | `procurement.list_receipts` | PUR-6 |
| `procurement/list_requisitions` | `procurement.list_requisitions` | PUR-12, MOB-5 |
| `procurement/match_policy` | `procurement.match_policy` | PUR-9 |
| `procurement/match_tie_out` | `procurement.match_tie_out` | PUR-11 |
| `procurement/po_cycle` | `procurement.po_cycle` | INV-12 |
| `procurement/tie_out` | `procurement.tie_out` | no screen |
| `projects/get_allocation` | `projects.get_allocation` | no screen |
| `projects/get_budget` | `projects.get_budget` | PROJ-3 |
| `projects/get_budget_event_by_dedupe` | `projects.get_budget_event_by_dedupe` | no screen |
| `projects/get_commitment` | `projects.get_commitment` | no screen |
| `projects/get_cost_center` | `projects.get_cost_center` | PROJ-3 |
| `projects/get_cost_center_by_code` | `projects.get_cost_center_by_code` | PROJ-3 |
| `projects/get_cost_entry` | `projects.get_cost_entry` | no screen |
| `projects/get_cost_entry_by_dedupe` | `projects.get_cost_entry_by_dedupe` | no screen |
| `projects/get_driver` | `projects.get_driver` | no screen |
| `projects/get_milestone` | `projects.get_milestone` | no screen |
| `projects/get_occurrence` | `projects.get_occurrence` | no screen |
| `projects/get_occurrence_by_key` | `projects.get_occurrence_by_key` | no screen |
| `projects/get_project` | `projects.get_project` | PROJ-2 |
| `projects/get_rate_profile` | `projects.get_rate_profile` | no screen |
| `projects/get_rate_version` | `projects.get_rate_version` | no screen |
| `projects/get_template` | `projects.get_template` | no screen |
| `projects/get_time_entry` | `projects.get_time_entry` | no screen |
| `projects/get_wip_evaluation` | `projects.get_wip_evaluation` | PROJ-3 |
| `projects/get_wip_evaluation_at` | `projects.get_wip_evaluation_at` | no screen |
| `projects/get_wip_policy` | `projects.get_wip_policy` | no screen |
| `projects/list_projects` | `projects.list_projects` | PROJ-1 |
| `receivables/get_allocation` | `receivables.get_allocation` | no screen |
| `receivables/get_conversion_by_quote` | `receivables.get_conversion_by_quote` | no screen |
| `receivables/get_open_item` | `receivables.get_open_item` | a screen helper (no row) |
| `receivables/get_open_item_by_header` | `receivables.get_open_item_by_header` | IN-10, IN-11 |
| `receivables/get_reversal_of` | `receivables.get_reversal_of` | no screen |
| `receivables/get_schedule` | `receivables.get_schedule` | IN-10 |
| `receivables/get_settlement` | `receivables.get_settlement` | IN-14 |
| `receivables/get_settlement_by_ref` | `receivables.get_settlement_by_ref` | no screen |
| `receivables/list_allocations_for_item` | `receivables.list_allocations_for_item` | IN-10, IN-14 |
| `receivables/list_allocations_for_settlement` | `receivables.list_allocations_for_settlement` | no screen |
| `receivables/list_item_events` | `receivables.list_item_events` | no screen |
| `receivables/list_open_items` | `receivables.list_open_items` | IN-2, IN-13 |
| `reconciliation/fetch_adjustment` | `reconciliation.fetch_adjustment` | no screen |
| `reconciliation/fetch_adjustment_by_key` | `reconciliation.fetch_adjustment_by_key` | no screen |
| `reconciliation/fetch_bank_line` | `reconciliation.fetch_bank_line` | BANK-4 |
| `reconciliation/fetch_match` | `reconciliation.fetch_match` | BANK-7, BANK-11 |
| `reconciliation/fetch_session` | `reconciliation.fetch_session` | BANK-5 |
| `reconciliation/fetch_session_line` | `reconciliation.fetch_session_line` | no screen |
| `reconciliation/fetch_session_lines` | `reconciliation.fetch_session_lines` | BANK-4 |
| `reconciliation/match_events` | `reconciliation.match_events` | no screen |
| `reconciliation/match_left_lines` | `reconciliation.match_left_lines` | BANK-7 |
| `reconciliation/session_matches` | `reconciliation.session_matches` | BANK-6 |
| `reporting/ap_aging` | `reporting.ap_aging` | REP-5 |
| `reporting/ar_aging` | `reporting.ar_aging` | IN-2, REP-4 |
| `reporting/balance_sheet` | `reporting.balance_sheet` | REP-2 |
| `reporting/coming_up` | `reporting.coming_up` | HOME-8 |
| `reporting/control_tie_out` | `reporting.control_tie_out` | REP-8 |
| `reporting/customer_statement` | `reporting.customer_statement` | REP-6 |
| `reporting/income_statement` | `reporting.income_statement` | REP-1 |
| `reporting/money_snapshot` | `reporting.money_snapshot` | IN-1, IN-2 |
| `reporting/overview` | `reporting.overview` | HOME-1, HOME-2, IN-1 |
| `reporting/trial_balance` | `reporting.trial_balance` | REP-3 |
| `reporting/vendor_statement` | `reporting.vendor_statement` | REP-7 |
| `revenue/current_version` | `revenue.current_version` | no screen |
| `revenue/get_contract` | `revenue.get_contract` | no screen |
| `revenue/get_version` | `revenue.get_version` | no screen |
| `sales/get_delivery` | `sales.get_delivery` | SALE-5 |
| `sales/get_order` | `sales.get_order` | SALE-5 |
| `sales/invoice_fulfilment` | `sales.invoice_fulfilment` | SALE-6, SALE-9 |
| `sales/list_deliveries` | `sales.list_deliveries` | SALE-5 |
| `sales/list_orders` | `sales.list_orders` | SALE-1 |
| `sales/order_cycle` | `sales.order_cycle` | INV-12 |
| `settlements/get_intent` | `settlements.get_intent` | PAY-4, PAY-6 |
| `settlements/get_payment` | `settlements.get_payment` | IN-15, PAY-7 |
| `settlements/get_payment_by_settlement` | `settlements.get_payment_by_settlement` | IN-14, IN-15, BANK-11 |
| `settlements/get_source_event` | `settlements.get_source_event` | no screen |
| `simulation/get_diff_report` | `simulation.get_diff_report` | no screen |
| `simulation/get_scenario` | `simulation.get_scenario` | no screen |
| `simulation/list_batches` | `simulation.list_batches` | no screen |
| `simulation/list_proposals` | `simulation.list_proposals` | no screen |
| `simulation/list_runs` | `simulation.list_runs` | no screen |
| `simulation/list_scenarios` | `simulation.list_scenarios` | AUD-8 |
| `tax/catalog` | `tax.catalog` | TAX-7 |
| `tax/gst-draft` | `tax.gst-draft` | TAX-1 |
| `tax/packs` | `tax.packs` | TAX-9 |
| `tax/preview` | `tax.preview` | TAX-7 |
| `tax/profile` | `tax.profile` | TAX-7 |
| `tax/registrations` | `tax.registrations` | TAX-9 |
| `tax/report` | `tax.report` | TAX-11 |
| `tax/resolve` | `tax.resolve` | TAX-12 |
| `temporal/account_activity` | `temporal.account_activity` | no screen |
| `temporal/coverage_report` | `temporal.coverage_report` | no screen |
| `temporal/get_manifest` | `temporal.get_manifest` | no screen |
| `temporal/journal_lines` | `temporal.journal_lines` | ACC-3 |
| `temporal/lineage_drilldown` | `temporal.lineage_drilldown` | no screen |
| `temporal/list_manifests` | `temporal.list_manifests` | AUD-8 |
| `treasury/cash_positions` | `treasury.cash_positions` | TRE-1 |
| `treasury/get_assumption` | `treasury.get_assumption` | no screen |
| `treasury/get_forecast` | `treasury.get_forecast` | TRE-3 |
| `treasury/get_forecast_run` | `treasury.get_forecast_run` | no screen |
| `treasury/list_assumptions` | `treasury.list_assumptions` | no screen |
| `treasury/list_cash_accounts` | `treasury.list_cash_accounts` | PAY-2, TRE-2 |
| `treasury/list_forecast_lines` | `treasury.list_forecast_lines` | no screen |
| `treasury/list_forecast_runs` | `treasury.list_forecast_runs` | TRE-3 |
| `treasury/list_scenario_evaluations` | `treasury.list_scenario_evaluations` | TRE-5 |
| `treasury/list_suggestions` | `treasury.list_suggestions` | TRE-4 |
| `workflow/active_set` | `workflow.active_set` | no screen |
| `workflow/autonomy` | `workflow.autonomy` | AI-3 |
| `workflow/get_approval` | `workflow.get_approval` | PAY-4 |
| `workflow/get_decision` | `workflow.get_decision` | no screen |
| `workflow/get_policy_set` | `workflow.get_policy_set` | AI-4 |
| `workflow/get_preview` | `workflow.get_preview` | no screen |
| `workflow/get_set` | `workflow.get_set` | no screen |
| `workflow/get_work_item` | `workflow.get_work_item` | no screen |
| `workflow/inbox_state` | `workflow.inbox_state` | HOME-10 |
| `workflow/list_approval_steps` | `workflow.list_approval_steps` | no screen |
| `workflow/list_approvals` | `workflow.list_approvals` | PAY-1, AI-9, AUD-1 |
| `workflow/list_decisions` | `workflow.list_decisions` | no screen |
| `workflow/list_policy_decisions` | `workflow.list_policy_decisions` | AUD-3 |
| `workflow/list_policy_rules` | `workflow.list_policy_rules` | AI-4 |
| `workflow/list_previews` | `workflow.list_previews` | AI-9 |
| `workflow/list_work_items` | `workflow.list_work_items` | AI-9, AUD-2 |
| `workflow/needs_you` | `workflow.needs_you` | HOME-3, TASK-1 |

## Appendix C. Other endpoints the product uses

| Endpoint | Used for | Agent |
|---|---|---|
| `/api/v1/copilot/{conversations,runs,proposals,suggestions,models,capabilities,trigger-runs,sessions,chat,tools}` | Chat runs, SSE events, proposal approve or reject, suggestion accept, model list, tool catalog | The agent itself; `tools/invoke` is the REST face of `tool_specs()` |
| `/api/v1/media`, `/media/stats`, `/media/{id}[/download\|/extract\|/suggest-fields]`, `/media/upload-url`, `/media/extraction-capabilities` | Upload, list, download, delete, OCR/AI extraction of documents | `list_media`, `get_media`, `extract_document_text`, `media_upload_url`, `delete_media` (UNGATED) |
| `/api/v1/preferences` | Currency, country, financial-year start, business type | none (gap) |
| `/api/v2/finance/identity/{members,invite-links,organizations,provision-company,provisioning,entities,entity}` | Team, invites, onboarding, entity lookup | none (person-only) |
| `/api/v2/finance/capabilities`, `/outcomes/by-id/{id}`, `/outcomes/{op}/{key}` | Access summary; command outcome recovery after a timeout | none |
| `/auth/tenants`, `/auth/workspaces`, `/auth/invitations/{token}/accept`, `/auth/callback`, `/dev/token` | Workspaces and sign-in | none |
| `/api/v1/local/{session,status,cloud/*,gmail/*}` | Local binary only: session, cloud AI connection, Gmail import | none |
| `/api/v2/admin/*` | Operator app | none |
| `/ws/chat`, `/graphql` | Retained wire-parity surfaces; the current web app calls neither | n/a |

