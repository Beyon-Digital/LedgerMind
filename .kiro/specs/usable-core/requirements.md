# Usable core (roadmap Phase 1)

Scope: make flows that already exist in the backend work end to end in web and mobile, and lay the design foundation later phases build on. Gap IDs refer to [the roadmap](../../../docs/roadmap/2026-11-ai-run-suite.md). Nothing here adds autonomous AI behaviour; that is Phase 2 under [ADR-0011](../../../docs/finance-os/adr/0011-policy-bounded-ai-autonomy.md).

1.1 WHEN a screen is built or restyled in this phase THEN it SHALL use the shared design specification (`/Users/jai/.agents/DESIGN.md`) with Radix-based primitives, Lucide icons and token-only styling, and SHALL pass the spec's token check and 375px/1280px light and dark screenshot review.
1.2 WHEN a form needs to choose a customer, vendor, payee, item, account or employee THEN it SHALL use one searchable entity picker that shows names, supports keyboard use, and never requires typing or displaying a raw identifier. (D5)
1.3 WHEN a screen is restyled THEN exact-money rendering through the existing four-decimal formatter, tabular numerals, tenant-scoped query keys and the recovery states for uncertain outcomes and locked periods SHALL be unchanged. (ADR-0012)

2.1 WHEN a bill is selected for payment and its vendor has no payee bank record THEN the app SHALL offer to add one in place using `commercial.beneficiary.register`, show only the masked account afterwards, and return the user to the payment. How the real account number is stored depends on owner decision 1 in tasks.md: the server accepts only a masked display and an opaque reference. (A1)
2.2 WHEN a payee's bank details change THEN the app SHALL create a revision through `commercial.beneficiary.revise` and SHALL warn that pending payment approvals for that payee will be invalidated.
2.3 WHEN a workspace has no cash account THEN statement import and receipt entry SHALL offer to open one through `banking.account.open` instead of linking to the chart of accounts. (A2)
2.4 WHEN a user opens month-end close and no checklist exists THEN the app SHALL offer a starter checklist the user can edit and activate through `close.definition.create` and `close.definition.activate`. (A3)
2.5 WHEN a closed period must be reopened THEN a user holding the required capability SHALL be able to do so with a recorded reason, and the screen SHALL state what reopening changes. `close.period.reopen` needs a server-bound approval no client can request today, so this depends on owner decision 2 in tasks.md. (A3)
2.6 WHEN a workspace needs employees to claim expenses THEN the app SHALL create them as parties with the PAYEE role and SHALL let an expense claim choose the claimant by name. (A4)
2.7 WHEN a workspace owner wants to add a teammate THEN the app SHALL provide invite and role screens, subject to the backend support confirmed in the first design task; if the identity service cannot support it the requirement SHALL be recorded as deferred and the "invite your team later" onboarding text removed. (A14)

3.1 WHEN a draft invoice exists THEN the invoice list SHALL show it, and opening it SHALL resume editing. (A6)
3.2 WHEN an issued invoice needs to change THEN the app SHALL offer void, correct, and cancel-and-replace through `commercial.document.void`, `correct` and `cancel_replace`, SHALL show what each does to the books, and SHALL require a reason.
3.3 WHEN an invoice is in review before issue THEN the screen SHALL show the computed lines and totals from the same calculator the issue step uses, or SHALL state plainly that totals are computed on issue; it SHALL NOT show an empty total.
3.4 WHEN an invoice is issued THEN the user SHALL be able to download a print-ready PDF. Sending by email is excluded here and belongs to roadmap Phase 7.
3.5 WHEN a user records money received against an invoice and later finds it wrong THEN the app SHALL offer reversal or correction through the existing `corrections` commands.

4.1 WHEN a user adds a bill by hand THEN the app SHALL provide a form that creates a registered bill without an uploaded document, with vendor, reference, dates, currency, lines, and expense account coding. (Bills currently exist only through upload.)
4.2 WHEN a bill draft is saved and then found to be wrong THEN the user SHALL be able to edit it until it is submitted.

5.1 WHEN a user imports a bank statement THEN CSV (with a column-mapping step) and OFX/QFX SHALL both be accepted up to the backend limit, and the dialog SHALL state that limit. (A2)
5.2 WHEN an import is ambiguous or contains duplicates THEN the review step SHALL show each case and require a decision before commit.

6.1 WHEN a user opens expenses THEN the app SHALL list claims with status and offer review, approve, reject and post through the existing `expenses.claim.*` commands. (A4)

7.1 WHEN a user opens a report THEN the app SHALL offer a date range (or as-at date for the balance sheet) that is passed to the read, and SHALL show the range in the title. (A13)
7.2 WHEN reports are listed THEN AP aging, AR aging, customer statement and vendor statement SHALL be reachable, because the reads already exist.
7.3 WHEN a report is shown THEN the user SHALL be able to print it and export it as CSV. The cash-flow statement is excluded and belongs to Phase 7.

8.1 WHEN a workspace needs its next fiscal year THEN a new command SHALL create it with its periods, enforcing no overlap or gap with the previous year, tenant isolation, idempotency and audit; the command SHALL be listed in the capabilities inventory. (A11)
8.2 WHEN a fiscal year ends THEN the balance sheet SHALL still balance without a posted closing entry, by showing profit not yet closed to equity as its own line ("Earnings not yet closed to equity"). (Amended 2026-11-18: a closing journal dated inside the year would zero that year's income statement because reporting does not exclude closing journals, so posting one is deferred until reporting can exclude it.)
8.3 WHEN a workspace is provisioned, and for every existing workspace through an idempotent backfill, THEN a default workflow policy set SHALL exist whose effect is review-required for every operation, so approved previews can execute and behaviour matches today's human-approval default. (A10)
8.4 WHEN a user opens projects THEN a list read SHALL exist and the screen SHALL show projects by name. (A7)

9.1 WHEN a user chooses "forget" in AI settings THEN either a real command clears the stored memory or the control SHALL be removed; it SHALL NOT report success without doing anything. (A8)
9.2 WHEN a path is unknown THEN the app SHALL show a not-found page rather than Overview. (A9)
9.3 WHEN copy describes a route or feature as a placeholder, pending or not yet wired THEN it SHALL be removed or made accurate; the mobile "Go to payments" action SHALL open the real payments screens. (A9)
9.4 WHEN suggestion rows show amounts THEN they SHALL use the workspace base currency, not a fixed symbol. (A5)
9.5 WHEN no language-model provider is configured, or only the mock provider is, THEN Copilot SHALL say so and point to where it is set, instead of failing the run. (A12)

10.1 WHEN a suggestion or workflow approval appears in Tasks or the Home decision list THEN the user SHALL be able to open the underlying record and accept or reject it in place, using `/api/v1/copilot/suggestions/{id}/accept` and the reconciliation accept and reject routes, or `workflow.approval.decide`. (A5)

11.1 WHEN inventory or projects show an item, warehouse, project or party THEN they SHALL show its name with the identifier available only as secondary detail. (A7)
11.2 WHEN movements are searched THEN the user SHALL pick the item through the entity picker, not paste a UUID.
