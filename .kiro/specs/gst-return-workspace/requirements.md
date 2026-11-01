# GST return workspace

1.1 WHEN a user opens Taxes THEN desktop and mobile SHALL offer a monthly GST draft with Add records, Check questions, Review totals and Export steps.
1.2 WHEN a month is still open or evidence is incomplete THEN the app SHALL show a draft with explicit unresolved questions and SHALL NOT claim filing readiness.
2.1 WHEN reviewed in-period sales and credit notes are summarized THEN the engine SHALL calculate exact decimal component totals with credit notes reversing their corresponding values.
2.2 WHEN a document is unreviewed, excluded or outside the selected month THEN it SHALL NOT contribute to those totals.
2.3 WHEN purchases are summarized THEN recorded purchase tax SHALL remain distinct from eligible ITC and net tax payable.
3.1 WHEN a draft is saved THEN the canonical command boundary SHALL enforce scope, capability, expected revision, idempotency and append-only audit history.
3.2 WHEN an agent reads a draft THEN MCP SHALL use the same entity binding and read authorization as the UI.
4.1 WHEN Gmail is connected THEN the local runtime SHALL request only read-only access using PKCE and one-use expiring state and retain credentials only in owner-only local storage.
4.2 WHEN an attachment is selected THEN it SHALL enter the document vault and remain unreviewed until a human checks its fields.
5.1 WHEN a review package is exported THEN it SHALL identify its revision, digest, sources, issues and draft-only status.
5.2 WHEN official offline-tool CSV files are offered THEN every active outward document SHALL pass the supported section, exact precision, rate, place-of-supply and completeness gates; unsupported documents SHALL block the package rather than disappear from it.
5.3 WHEN an offline-tool CSV package is exported THEN it SHALL identify the official template version/source and require completion and validation in the official tool before generating portal JSON; it SHALL NOT upload or file a return.
6.1 WHEN GSTR-2B is imported THEN monetary JSON lexemes SHALL retain their exact values and the statement SHALL match the recipient GSTIN and month.
6.2 WHEN an ordinary purchase is reconciled THEN supplier GSTIN, document number, date, type, reverse-charge flag and exact component amounts SHALL determine its match; one statement row SHALL NOT establish credit for multiple documents.
6.3 WHEN ITC is reviewed THEN an exact match SHALL remain separate from eligibility; explicit treatment, individual evidence conditions, statement completeness and purchase completeness SHALL gate the eligible-credit result.
6.4 WHEN a statement import contains unsupported nonempty tables THEN it SHALL remain incomplete and SHALL identify those omissions.
7.1 WHEN reviewed sales are classified THEN the engine SHALL prepare supported GSTR-1/GSTR-3B schedules using explicit treatment and place of supply, and SHALL surface unresolved classifications.
7.2 WHEN foreign-currency or reverse-charge documents contribute to schedules THEN confirmed INR valuation and, where relevant, reverse-charge tax-payment evidence SHALL be required; neither a card conversion nor a model suggestion SHALL supply that confirmation.
7.3 WHEN liability and candidate credit are displayed THEN the app SHALL NOT infer net tax payable by component subtraction or claim complete statutory coverage.
8.1 WHEN supported documents are extracted THEN text PDFs SHALL retain page boundaries, scanned PDFs SHALL use bounded local rendering/OCR, and XLSX cells SHALL retain sheet/address provenance without evaluating formulas or verifying their caches.
8.2 WHEN optional cloud suggestions are requested THEN explicit per-document opt-in and a configured provider SHALL be required; returned values SHALL be unique verbatim source spans, remain unreviewed and SHALL NOT create accounting actions or eligibility conclusions.
9.1 WHEN bank/card evidence is normalized THEN amounts SHALL remain exact and currency, date convention, direction and source identities SHALL be preserved; ambiguous rows SHALL be reported rather than guessed.
9.2 WHEN payment-to-invoice matches are proposed THEN exact amount/currency/direction/date and merchant/reference evidence SHALL be required; ambiguity and incomplete statement coverage SHALL remain visible.
9.3 WHEN payment review choices are exported or shared THEN they SHALL remain separate supporting evidence and SHALL NOT change GST totals or post ledger transactions.

10.1 WHEN money is received before an invoice is issued THEN the draft SHALL retain a separate source-linked advance entry with explicit payment, supply, registration and invoice-status fields; unknown amounts, dates, currency and identity SHALL remain blank and unreviewed.
10.2 WHEN a client’s GST registration is pending THEN that status SHALL NOT by itself exclude the advance or defer its tax treatment.
10.3 WHEN an outstanding domestic taxable services advance is reviewed THEN explicit exact received value, taxable value, tax components, rate and place of supply SHALL determine supported Table 11A and GSTR-3B 3.1(a) schedules; gross receipts SHALL NOT be treated as a derived taxable value or an inferred GST-inclusive amount.
10.4 WHEN an advance is covered by an invoice in the same period THEN one included, reviewed and section-resolved invoice for the same customer, period, currency, place of supply and rate SHALL be linked; its value and components SHALL cover the advance and combined allocations, and the advance SHALL NOT be added again.
10.5 WHEN a receipt voucher or customer documentation is missing THEN the app SHALL show documentation questions without treating that absence as a tax-deferral rule for an otherwise known services advance.
10.6 WHEN goods, foreign-currency, prior-period or other unsupported advance treatment needs confirmation THEN the draft SHALL retain an explicit review state rather than applying a general services-advance rule.
10.7 WHEN advances remain outside an included same-period invoice THEN invoice-only offline exports SHALL be blocked so advance liability or unresolved treatment cannot be silently omitted; supported advance review schedules SHALL remain in working papers.
10.8 WHEN invoices and advances are added or imported THEN the combined count SHALL remain at most 100; asynchronous evidence results SHALL NOT overwrite a newer or unmounted draft.
