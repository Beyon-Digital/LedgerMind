# LedgerMind: audit and roadmap to an AI-run tax and business suite

Status: approved 18 November 2026. Decisions are recorded in [ADR-0011](../finance-os/adr/0011-policy-bounded-ai-autonomy.md) (AI autonomy) and [ADR-0012](../finance-os/adr/0012-shared-design-system-migration.md) (design system). Phase 0 progress is tracked at the end of this file.

## Context

The goal is to turn LedgerMind from a working-but-patchy finance app into a service where the AI does the bookkeeping and tax work and people review it. That needs four things the product lacks today: an AI that can act across the whole product (not only post journals), a tax engine that is configured per location instead of compiled in, complete and correctable supplier/customer/item data, and the missing suite pieces (orders, stock turnaround, notifications, payroll, and so on).

Three read-only audits (finance backend, AI layer, web/mobile/admin clients) produced the gap list below. Nothing was changed.

**The main finding:** the backend is much broader than the UI suggests. It has 305 finance commands across ledger, AR/AP, procurement, inventory, projects, assets, FX, close and approvals, with no `todo!` or `unimplemented!` anywhere. The product feels like a broken MVP for three reasons:

1. The web app surfaces a fraction of the backend, and several core flows dead-end because their setup screens were never built.
2. The AI can read widely but can complete exactly one kind of write (a journal entry), is only ever started by a chat message, and has no autonomy settings.
3. Tax is two disconnected halves: a calculator that needs a hand-picked code on every line, and India-only return papers built from records the client types in.

So most of the work is wiring, AI reach and tax depth, not a rewrite.

## Audit: what exists today

| Layer | State |
|---|---|
| Ledger, periods, close, approvals, audit | Implemented |
| AR, AP, payments, expenses, quotes, credit/debit notes | Implemented in the backend; live payment release disabled |
| Procurement (requisition, PO, receipt, 3-way match) | Implemented in the backend; UI has requisitions only |
| Inventory | Partial: items, warehouses, movements, weighted-average cost; UI read-only |
| Banking and reconciliation | Partial: CSV/OFX import, no feeds |
| Tax calculation | Partial: 6 compiled-in rate packs (IN, EU, UK, GCC, AU/NZ, US approximate) |
| Tax returns and filing | Stub: India GSTR-1/3B review papers from client-entered records |
| Parties (customers, suppliers) | Backend implemented; UI captures name, email, phone, notes only |
| Copilot chat (ask / analyze / act) | Implemented; 42 tools, 2 of which post to the ledger |
| Proactive or scheduled AI | Absent (scheduled automations run fixed read calls with no model) |
| Payroll, notifications, outbound webhooks, report export | Absent |
| Admin console (`apps/admin`, uncommitted) | Working: tenants, plans, AI providers |

## Gap list

IDs are used by the roadmap. "Backend has it" means the command exists and only the tool or screen is missing.

### A. Broken today (a user hits these in the first hour)

- **A1** Payments cannot be prepared: bills need a payee bank record and no screen creates one. Backend has `commercial.beneficiary.register`.
- **A2** Bank import dead-ends: it needs a registered cash account and no screen opens one (`banking.account.open` exists). The dialog parses OFX only, capped at 8 KiB; CSV is not wired.
- **A3** Month-end close stops at "No close checklist is configured"; no screen authors one (`close.definition.*` exist) and there is no reopen screen.
- **A4** Expense claims ask for a raw employee UUID that nothing can create; no claims list or review.
- **A5** Tasks and Home "next decisions" cannot be actioned; the suggestion accept/reject endpoints are unused by any client; currency is hard-coded to ₹.
- **A6** Draft invoices vanish from every list; issued invoices cannot be voided, credited, corrected, printed or sent (backend has void/correct/cancel-and-replace; the email sender is a test fake).
- **A7** Inventory and Projects require pasted UUIDs and show truncated IDs instead of names.
- **A8** "Forget private preferences" reports success without calling anything.
- **A9** Mobile "Go to payments" opens a placeholder although real screens exist; stale "placeholder" copy in several pages; unknown URLs silently render Overview.
- **A10** The approval policy engine denies by default and nothing creates a policy set, so approved previews cannot execute.
- **A11** No command creates later fiscal years, and there is no year-end close to retained earnings.
- **A12** `docker-compose.yml` defaults the model provider to `mock`, whose script is empty, so every chat run fails until a real provider exists. The admin-selected database default takes precedence over the environment variable, so this only bites before an admin picks a provider. Phase 0 made the variable overridable; the app still needs a clear "no model configured" state (Phase 1).
- **A13** Reports have no date range, export or print; no cash-flow statement; AP aging and statements exist in the backend but not the UI.
- **A14** No user invites or role management in the tenant app, although onboarding promises it.

### B. AI as operator

- **B1** Tool reach: one completable write (`journal.post`) plus four previews. No tools for invoices, bills, parties, payments, bank import, reconciliation, close, inventory, procurement, expenses, tax drafts or approvals.
- **B2** No autonomy policy: no levels, thresholds or per-tenant AI settings. The journal path (`finance/copilot/act_gate.rs`) creates an approval and approves it itself; the policy engine is not consulted; there is no amount cap.
- **B3** Ungoverned side doors: `POST /api/v1/copilot/tools/invoke` and the local MCP surface post with no approval step.
- **B4** Nothing starts an AI run except a chat message. No triggers for a document upload, a bank line or a deadline. Scheduled automations call no model; `copilot/automation.rs` is dead code; the eval job adapter is unbound.
- **B5** Thin context: no business profile in the prompt, attachments are stored but never sent to the model, memory is unused, no retrieval, no token streaming, live events are single-instance.
- **B6** Intake: the server never turns an extraction into a draft; the hosted build ships without OCR; no email-in; no bank feeds.
- **B7** AI is not the primary action in the UI: Copilot is a separate page with no docked panel, "Add document" is the filled button on every page, no record screen hands off to Copilot, proposals show raw JSON, there is no cross-conversation review queue and no "AI did this" feed.
- **B8** No per-tenant model choice, usage metering, or record of which provider served a run; no live-model evals.
- **B9** No tax-specific AI work: HSN/SAC classification, deadline tracking, return preparation.

### C. Tax engine

- **C1** Not configurable at runtime: packs are JSON compiled into the binary behind a static registry. The extension layer's country-pack rows (`TaxRate`, `ReturnForm`, `PaymentFile`) exist but nothing reads them.
- **C2** Two disconnected halves: the entity tax profile only produces previews; registrations and tax codes are a separate path reachable only through Copilot tools; disable and upgrade are exposed nowhere.
- **C3** No automatic determination on documents: every line needs an explicit code; nothing resolves from party, address or place of supply; document tax is stored with no jurisdiction or registration, so the tax report cannot see it; the jurisdiction column is 2 characters and cannot hold `US-CA`; input tax on bills posts to a payable account instead of a credit/receivable account.
- **C4** Returns are not derived from the books: GST records are typed in by the client, the GSTR-2B statement has no parser, and `ready_to_file` is always false.
- **C5** Absent: HSN/SAC, TDS/TCS and other withholding, e-invoicing (IRN), e-way bills, tax periods and a filing calendar, liability settlement and payment, any authority submission, income tax, returns for any country other than India, US local rates and nexus.
- **C6** UI: the GST tab shows for every country; no tax code management outside custom rules; no liability report.

### D. Supplier and customer data

- **D1** The contact form captures name, email, phone and notes. The backend already stores addresses, tax identities, payment terms, multiple roles and bank details; none are surfaced.
- **D2** No credit limit, default currency, or default tax treatment on a party.
- **D3** Tax ID validation checks shape only (a GSTIN checksum exists in the GST module but is not applied to parties).
- **D4** Correction is weak: duplicates are flagged only on legacy import by exact name, there is no merge, no reactivate, email and phone cannot be cleared, and every list load fires an import command. The legacy `contacts` table is still read.
- **D5** No searchable entity picker anywhere; forms use plain selects, free text or UUIDs.
- **D6** No bulk import or bulk correction, and no AI clean-up pass.

### E. Inventory and turnaround

- **E1** Two unlinked catalogs (`catalog_items` for documents, `inv_items` for stock); invoice and bill lines carry no item.
- **E2** No sales order and no delivery or shipment; `commercial.document.fulfill` records a state without moving stock.
- **E3** Purchase orders, receipts and 3-way matching exist in the backend with no UI.
- **E4** Weighted-average costing only; no FIFO, lots, serials, expiry or landed cost.
- **E5** No reorder point, lead time, or turnaround measures (order-to-delivery, PO-to-receipt, stock turns, days on hand).
- **E6** No screens to create items or warehouses, or to receive, adjust or transfer stock.

### F. Rest of the suite

- **F1** Payroll: absent.
- **F2** Notifications, reminders and dunning: absent; document email delivery is test-only.
- **F3** Live payment release is disabled; no payment runs or bank payment files; no bank feeds; no CAMT/MT940.
- **F4** Multi-currency allocations are disabled in AR/AP; the secondary-books guard still blocks.
- **F5** Straight-line depreciation only; leases disabled; no GL budgets or budget-vs-actual; no cash-flow statement.
- **F6** No outbound webhooks or live connectors.
- **F7** Read-only workbenches: assets, treasury, consolidation, automations, journal (no reversal); projects has no list read.
- **F8** Onboarding has no guided setup (opening balances, bank, tax, chart import); the starter chart is not country-specific.
- **F9** Recurring invoices, quotes and credit notes have no UI.

### G. Cross-cutting decisions

- **G1** Two design systems conflict: the shared spec (`/Users/jai/.agents/DESIGN.md`: warm neutrals, terracotta accent, shadcn/Radix/Tailwind, no purple) and the repo's `docs/ui-spec.md` (violet accent, custom `@finops/ui` kit, illustrations). The admin app uses a third.
- **G2** `AGENTS.md` states the copilot is advisory-only. Autonomy needs that invariant rewritten deliberately, not eroded.
- **G3** A large uncommitted change set (admin platform, provider registry, migrations 000005 to 000008) is in the working tree and should land before roadmap work starts.
- **G4** Stale docs: `docs/finance-os/README.md` and ADR-0010 still say implementation is pending; `docs/ux-v2/design-map.json` marks every screen unimplemented.

## Decisions taken (18 Nov 2026)

| Question | Decision |
|---|---|
| Launch jurisdiction | India first, end to end; the engine becomes data-driven so other countries are added as packs |
| AI autonomy | Policy-bounded: the AI posts routine work on its own within workspace rules and queues the rest. Payments and filings always need a person |
| Reach outside the app | Prepare and export. No filing partner, bank feed or live payment release in this roadmap |
| Design system | The shared spec (`/Users/jai/.agents/DESIGN.md`) governs; screens migrate as they are rebuilt and `docs/ui-spec.md` is retired |

## Approach

Three design choices carry most of the plan. Each reuses something the audit found already built.

1. **One governed write path for the AI, built on the existing policy engine.** `finance/workflow/policy.rs` already evaluates rules on channel, amount and payload facts and returns ALLOW, DENY or REQUIRE_APPROVAL. Today the AI's journal path skips it and approves its own request. Instead, every AI write becomes: tool call → `workflow.preview.create` → `policy::evaluate_and_record` → execute on ALLOW, queue for a person on REQUIRE_APPROVAL, refuse on DENY. The chat approve click, `tools/invoke` and MCP all go through it. Autonomy settings are just policy sets, so no second rules system is needed. Rejected alternative: a separate "autonomy level" flag checked in the copilot. It would duplicate the policy engine and leave the side doors open.

2. **Tax packs become runtime extension packs.** `finance/extensions/` already has register → review → activate, effective-dated config rows (`TAX_RATE`, `RETURN_FORM`, `PAYMENT_FILE`) and capability levels (`CalculationSupport`, `ReturnPreparation`, `SubmissionAdapter`). Nothing in tax reads it. The tax registry (`tax/provider.rs::providers`, a static `OnceLock`) moves to reading activated packs from the database, with the six bundled JSON packs loaded as seed data. Determination rules (place of supply, reverse charge, item category, party treatment) become pack data; the `TaxProvider` trait stays for coded overrides such as India. "Prepare and export" maps to `ReturnPreparation`; partner filing later slots in as `SubmissionAdapter` without redesign. Rejected alternative: a new plugin runtime. The extension layer already covers the lifecycle.

3. **AI tools generated from the command registry, not hand-written.** `api/v2/ops.rs` lists all 305 commands with their capabilities and scopes. Tool contracts are derived from it and grouped into small per-domain sets (receivables, payables, banking, parties, inventory, tax, close) loaded per agent profile, so the model never sees 300 tools at once. Rejected alternative: writing each tool by hand as `copilot/tools.rs` does today, which is why reach stopped at one write.

Every phase keeps the stated invariants: exact decimal money, audit before forwarding, append-only history, tenant isolation through `db::routing`, and a green golden parity suite. Each phase gets its own spec under `.kiro/specs/<feature>/` (requirements, design, tasks, one property test per numbered property) before code, per the repo convention.

## Roadmap

Sizes are relative (S, M, L, XL). Phases 2 and 4 can run side by side; they touch different modules.

### Phase 0: Clear the ground (S)

- Land or park the uncommitted admin-platform change set (G3). Roadmap work starts from a clean tree.
- Save this gap list and roadmap to `docs/roadmap/2026-11-ai-run-suite.md`.
- Write two ADRs under `docs/finance-os/adr/`: policy-bounded AI autonomy (replaces the "advisory-only" line in `AGENTS.md` with "every AI write passes the policy gate and is audited before it is forwarded") and the design-system migration (G1, G2).
- Mark `docs/ui-spec.md` superseded; fix the stale status lines in `docs/finance-os/README.md`, ADR-0010 and `docs/ux-v2/design-map.json` (G4).
- Change the `docker-compose.yml` default away from the empty `mock` provider, or make the app say clearly that no model is configured (A12).

### Phase 1: Make what exists usable (L) — gaps A1 to A14, D5

Mostly screens over commands that already exist. This phase also lays the design foundation every later phase builds on.

- **Design foundation:** Tailwind, shadcn/Radix primitives and Lucide in `packages/ui`; shared-spec tokens in `packages/design-tokens`; a searchable `EntityPicker` for parties, items and accounts (D5). Replace the hand-rolled Modal/Select/Segmented as screens are touched. Read `/Users/jai/.agents/skills/frontend-design-spec/SKILL.md` and `DESIGN.md` first, as the user instructions require.
- **Setup screens that unblock flows:** payee bank records (`commercial.beneficiary.register`), cash accounts (`banking.account.open`), close checklist authoring and reopen (`close.definition.*`, `close.period.reopen`), employees as PAYEE parties for expenses, user invites and roles.
- **Finish half-built flows:** list and resume draft invoices; void, credit and correct issued ones; expense claims list and review; CSV bank import and a realistic file size limit; report date ranges plus AP aging and statements; names instead of UUIDs in Inventory and Projects.
- **Backend fills:** a command to open the next fiscal year and a year-end close (A11); a default policy set seeded at provisioning in `identity/seed.rs` so approved previews can execute (A10); a projects list read.
- **Honesty fixes:** real "forget" for AI memory or remove the button (A8); a not-found page; remove stale placeholder copy; fix the mobile payments route (A9); currency from the workspace instead of ₹ (A5).

Representative files: `apps/web/src/app/routes.tsx`, `apps/web/src/features/{payments,banking,close,expenses,money-in,reports,contacts}/`, `packages/ui/src/`, `apps/core/src/identity/seed.rs`, `apps/core/src/finance/close/`.

### Phase 2: The AI as operator (XL) — gaps B1 to B6, B8

- **2a Governed write path (B2, B3).** Generalize `finance/copilot/act_gate.rs` into the single agent gate described in Approach 1. Remove the self-approval. Add policy facts the rules can test: operation, amount, party known or new, extraction confidence, period open. Ship three presets as policy sets: "Review everything", "Routine on its own" (caps and known parties), and custom. Hard-code two rules no preset can relax: payment release and marking a return as filed always require a person. Route `POST /api/v1/copilot/tools/invoke` and `mcp.rs` through the same gate. Delete dead `copilot/automation.rs`.
- **2b Tool reach (B1).** Generate tool contracts from `api/v2/ops.rs`; group by domain in `copilot/capabilities.rs`; extend the four agent profiles in `finance/copilot/enterprise/`. Human-readable previews for each write (what changes, which accounts, how much), reusing the pattern in `finance/copilot/sme/previews.rs`.
- **2c Triggers (B4, B6).** A model-backed `agent.run` job in the worker (`finance/jobs/compose.rs`), started by events: document registered → extract → draft bill or invoice; bank import committed → propose and confirm matches; schedule → daily sweep and the tax calendar. Move run execution out of the API process and replace the in-process fanout with Redis as its own comments suggest. Enable OCR in the hosted image. Add email-in as a document source.
- **2d Context and memory (B5).** Put the business and tax profile in the system prompt; send attachments to the model; use `agent.memory.record` in the run loop with a real forget; stream tokens (`message.delta` is defined but never sent).
- **2e Accountability (B8).** Record the provider and model on every run; meter usage per workspace into the admin console; bind the eval model adapter so live-model evals run; extend `tests-container/tests/copilot_evals.rs::cases()` for every new tool group and each policy outcome.

### Phase 3: AI-first product surface (L) — gaps B7, A5

- **Home becomes the work feed**, in three lists: "Done for you" (auto-executed items with a correct or undo action), "Needs you" (one review queue across all conversations and triggers), "Coming up" (deadlines and expected documents).
- **Copilot is the primary action on every screen:** a docked panel at 1280px and up, a full page below; each record screen (invoice, bill, party, item, bank line, return) opens it with that record as context. "Add document" becomes one of the things you hand to the AI, not a competing primary button.
- **Proposals as readable changes**, never raw JSON: before and after, accounts touched, tax effect, the rule that allowed or held it.
- **Autonomy settings screen** over the Phase 2 policy presets, and an AI activity log filtered from the audit trail.
- **In-app notifications** for items needing review.
- Mobile parity in `apps/mobile` and `packages/ui-native`. Screenshot QA at 375px and 1280px, light and dark, per the shared spec.

Representative files: `apps/web/src/features/{home,tasks,ask}/`, `apps/web/src/app/AppShell.tsx`, `apps/web/src/app/nav.ts`.

### Phase 4: Supplier, customer and item data (L) — gaps D1 to D6, E1

- **Full party record in the UI** over tables that already exist in `finance/commercial/master_data/`: addresses by kind, tax identities, payment terms, roles, bank details.
- **New fields (migration):** credit limit, default currency, default tax treatment (registered, unregistered, composition, SEZ, overseas).
- **Validation:** checksum validators per identity type on `upsert_tax_identity`, reusing `valid_gstin` from `tax/gst`; derive state from GSTIN and flag a mismatch with the address.
- **Correction:** duplicate detection on every create and update (tax ID, normalized name, email); a merge command that keeps both histories and redirects through an alias, never rewriting posted documents; reactivate; clearing optional fields; stop firing `commercial.contacts.import` on every list load; retire the legacy `contacts` reads.
- **Bulk:** CSV import and bulk edit with a preview step.
- **One item master (E1):** link `catalog_items` to `inv_items`; add HSN/SAC and a tax category to the item; put the item on invoice and bill lines.
- **AI data steward:** a scheduled agent run that proposes fixes (missing tax IDs, duplicates, state mismatches, unclassified items) through the policy gate.

### Phase 5: Tax engine, India first (XL) — gaps C1 to C6, B9

- **5a Runtime packs (C1).** As in Approach 2. Acceptance test: register and activate a new country's VAT pack in a container test with no code change, then calculate tax with it.
- **5b One setup path (C2).** Saving a tax profile enables the registration and creates its codes; expose enable, disable and upgrade in `api/v2/tax.rs` and the UI; show India-only tabs only for India (C6).
- **5c Automatic determination (C3).** `finance/commercial/documents/calc.rs` resolves the code from item category, party tax identity and place of supply via `resolve_tax`; a manual override is allowed and audited. Stamp jurisdiction and registration on `commercial_line_taxes` and journal metadata so the tax report sees document tax; widen the jurisdiction column; correct input tax to post to a credit account. All forward-only: new pack revisions and new migrations, no edits to posted history.
- **5d India depth (C5).** HSN/SAC with AI-suggested classification; reverse charge; composition scheme; input-credit eligibility rules; TDS/TCS as a withholding pack type applied on bills and payments; e-invoice and e-way bill JSON export.
- **5e Returns from the books (C4).** Build `GstRecord`s from issued documents instead of client entry; parse the GSTR-2B JSON and reconcile purchases; export GSTR-1 and GSTR-3B in portal format; tax periods, a filing calendar, liability computation and a settlement journal when tax is paid; a person records the filing with its acknowledgment number and attached evidence.
- **5f AI tax operator (B9).** A monthly agent run prepares the return, lists exceptions, and puts it in "Needs you"; deadline reminders come from the calendar.

Representative files: `apps/core/src/tax/{provider,pack,registrations,gst}.rs`, `apps/core/src/tax/gst/`, `apps/core/src/finance/extensions/`, `apps/core/src/finance/commercial/documents/{calc,issue,posting}.rs`, `apps/core/src/api/v2/tax.rs`, `apps/web/src/features/tax/`.

### Phase 6: Inventory and order turnaround (L) — gaps E2 to E6

- **Screens over existing backend:** items and warehouses; receive, adjust and transfer stock; purchase orders, receipts and 3-way matching (`finance/procurement/`).
- **Sales side:** a sales order document and a delivery that issues stock and feeds the invoice; make `commercial.document.fulfill` move stock.
- **Turnaround:** reorder point and lead time per item; a read model for order-to-delivery time, PO-to-receipt time, stock turns, days on hand and aging stock; AI-drafted reorder purchase orders under the policy gate.
- **Costing:** FIFO alongside weighted average; lots, serials and expiry. Landed cost is deferred.

### Phase 7: Complete the suite (XL, independent streams) — gaps F1 to F9

In suggested order:

1. Outbound email: a real sender for document delivery, payment reminders and dunning (F2).
2. Sales documents UI: quotes, credit notes, recurring invoices, PDF (F9).
3. Reports: cash-flow statement, CSV/PDF export, GL budgets with budget-vs-actual (F5).
4. Payments: payment runs and bank payment files for upload; multi-currency allocation (F3, F4).
5. Guided onboarding: opening balances, bank, tax, chart import; country-specific starter charts (F8).
6. Workbench actions for assets, treasury, consolidation and automations; journal reversal (F7).
7. Outbound webhooks (F6).
8. Payroll, India first: salary structures, PF, ESI, professional tax, TDS on salary, payslips, ledger posting (F1). The largest single item; it reuses the Phase 5 withholding packs.

**Explicitly out of this roadmap** (per the reach decision): filing through a GSP or e-invoice partner, live bank feeds, live payment release, income-tax returns, and non-India return forms beyond the Phase 5a proof.

## Verification

Per phase, before it is called done:

- **Rust:** from `apps/core`, `CARGO_INCREMENTAL=0 cargo test`, the container suite via `scripts/run-suite-counted.py` (Docker required; the probe is fail-closed), and both clippy invocations with `-D warnings`. One cargo process at a time.
- **Contracts:** golden parity suite and `schema_diff.rs` stay green; new tables arrive only as new migrations.
- **AI:** new cases in `copilot_evals.rs` for each tool group, plus one test per policy outcome (allowed and executed, held for review, denied) and one proving `tools/invoke` and MCP cannot bypass the gate.
- **Web and mobile:** `npx turbo run lint --filter=@finops/web` at zero warnings, typecheck, and screenshots at 375px and 1280px in light and dark against the shared spec checklist.
- **End-to-end scenario per phase, run in the browser against a local stack:**
  - Phase 1: new workspace → open bank account → import statement → register payee → pay a bill → close the month.
  - Phase 2 and 3: upload a supplier bill with no chat message → the AI drafts and, under "Routine on its own", posts it → it appears in "Done for you"; a bill over the cap appears in "Needs you".
  - Phase 4: create a supplier with a bad GSTIN (rejected), a duplicate (flagged), then merge two records and confirm open items follow.
  - Phase 5: issue intra-state and inter-state invoices with no tax code chosen → correct CGST/SGST and IGST → GSTR-1 and GSTR-3B export matches the ledger tax report to the paisa.
  - Phase 6: sales order → delivery → stock falls, COGS posts, invoice drafts; item drops below reorder point → AI drafts a purchase order.

## First step on approval

Phase 0: save this document into the repo, write the two ADRs, and then write the Phase 1 spec under `.kiro/specs/` for review before any product code changes.

## Phase 0 progress (18 November 2026)

- [x] Roadmap saved here.
- [x] ADR-0011 (policy-bounded AI autonomy) and ADR-0012 (shared design system) written; ADR-0005 and the `AGENTS.md` invariant point to ADR-0011.
- [x] `docs/ui-spec.md` marked superseded for visual language; `docs/finance-os/README.md` and ADR-0010 status corrected (14 of 14 hard-cutover tasks `merged_verified`, checked in `tasks.json`).
- [x] `docker-compose.yml` model provider is now overridable by environment.
- [x] Phase 1 spec drafted at `.kiro/specs/usable-core/` for review.
- [ ] Land or park the uncommitted admin-platform change set. Left to the owner: it is their in-progress work and nothing was committed.
- [ ] `docs/ux-v2/design-map.json` per-screen statuses are stale (all 69 read "not implemented"). Not edited: each needs checking against the code, scheduled inside Phase 1.

## Phase 5a and 5b progress (18 November 2026)

- [x] Spec at `.kiro/specs/tax-runtime-packs/`.
- [x] 5a: tax reads activated packs from the extension registry; the six bundled packs install as reviewed seeds; determination rules are pack data; a new country's pack registers, activates, enables and calculates with no code change (`tests/tax_runtime_packs_db.rs`, against a real Postgres).
- [x] 5b: saving a tax profile enables its registration, accounts and codes atomically; `tax.registration.enable|disable|upgrade` and the packs, registrations and resolve reads are v2 endpoints; the Taxes page shows a registrations section and the GST tab only for India.
- [x] Container-suite run of `tax_runtime_packs.rs` and the full gate before merge: run on 20 November 2026 inside the Phase 5c verification (`tax_runtime_packs` 5 passed against real PostgreSQL in Docker, with the rest of the gate listed below).

## Phase 5c progress (20 November 2026)

Spec at `.kiro/specs/india-tax-determination/` (requirements, design with its review resolutions and the 19 owner decisions, tasks). Twelve slices (1, 2, 3, 4a, 4b, 5 to 11) as local commits on `feat/lane-tax`.

- [x] Stamping and report (slices 1 and 2): every issued tax row and journal tax line carries the code, pack, registration, item, HSN/SAC, category, place of supply and tax source, and every journal tax line says whether it reverses; the tax report counts credit notes, debit notes and voids as reductions, dates tax by accounting date, and is a v2 read (`/api/v2/finance/reads/tax/report`).
- [x] Input tax to credit accounts and the pure core (slices 3 and 4a): packs can declare an input account per component and bills post recoverable tax there; the resolver answers per registration with its own regions; determination settles a line only when exactly one candidate remains, treats an SEZ sale as an export and purchases from unregistered or composition suppliers as outside GST.
- [x] Determination on every path (slices 4b to 6): every draft path, quote conversion, recurring drafts, corrections, expense claims and the AI draft tools settle each line's tax by determination; issue and bill registration refuse unresolved, changed or out-of-force tax before a number is allocated; an AI override or an AI-chosen item is flagged for policy and the approver, and issuing stays a person's action.
- [x] Clients (slices 7 and 8): web invoice and bill review show each line's tax and how it was settled, with a Change dialog, place of supply and tax date, and refusals as sentences ("Review tax for <date>"); the phone shows the same, lets a person choose among candidates for an unresolved line, and points to the web for the rest.
- [x] Packs (slices 9 and 10): `in-gst 2026.2.0` chooses the rate from the item's slab category and posts input tax to 1410, 1420 and 1430; the Update dialog names both changes and the accounts it adds; the other five bundled packs are `2026.2.0` (a recoverable account 1400 for the VAT and GST packs, sales-only codes for `us-sales-tax`) and none determines. Registrations stay on their version until a person updates them, so nothing changed for any existing workspace.
- [x] Verification (slice 11): clippy on both manifests, counted default suite (with the DB-backed cases on a private PostgreSQL), container suite, web, api-client, ui and mobile checks, and a browser run on a local stack: a new India workspace, a Maharashtra and a Karnataka invoice with no code chosen (CGST 9% + SGST 9%, IGST 18%), a backdated invoice resolved through "Review tax for <date>", a bill posting IGST to 1430, a credit note, and the report per registration equal to the line-tax rows and the journal to the paisa. Screenshots, the defects it found and the stack notes are in `docs/qa/india-tax-determination-e2e/`.
- [ ] Not done in this phase, by design: reverse charge, imports, TDS/TCS, input-credit eligibility, HSN classification and e-invoicing (5d); returns from the books and the filing calendar (5e); the AI tax operator (5f). The GSTR-1 and GSTR-3B export of the Phase 5 verification scenario is 5e: the 5c half of that scenario (correct CGST/SGST and IGST with no code chosen, and the tax report equal to the books) is proven.
- [ ] Open from the 5c browser run, outside 5c: a new workspace has no document series and no account-role mappings, so its first Issue is refused with raw tokens (Phase 1 first-hour path); and the invoice review's lines table is clipped at 375px with five-digit amounts. The native screens have not been run in a simulator.

