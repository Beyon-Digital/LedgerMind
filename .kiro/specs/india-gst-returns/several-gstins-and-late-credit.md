# Several GSTINs, and input credit that arrives late: design

25 December 2026. Two additions to `design.md`. Part A lets one company hold several GST registrations. Part B claims input credit in the return of the month the supplier's invoice reaches GSTR-2B.

Official texts opened on 25 December 2026:

- Last day for input credit: section 16(4) of the CGST Act as CBIC Circular 237/31/2024-GST reproduces it (`cbic-gst.gov.in/pdf/circular-237-31-2024-GST.pdf`, paragraph 1.2): not after 30 November following the end of the financial year the invoice or debit note pertains to, or the annual return if that is furnished earlier.
- Registrations in different States are distinct persons (section 25(4)), and each location may run its own invoice series: CBIC sectoral FAQs, Food Processing 2 and 9, E-Commerce 22 (`cbic-gst.gov.in/hindi/sectoral-faq.html`).
- An invoice shows its supplier's GSTIN and a consecutive serial number, in one or several series, unique for a financial year: `cbic-gst.gov.in/gst-invoice-rules.html`.

The Act and Rules pages on `taxinformation.cbic.gov.in` could not be opened (certificate error).

## Part A. Several GSTINs

### A.1 What assumes one registration today

| Place | Assumption |
|---|---|
| `tenant_tax_registrations` | `UNIQUE (pack_id, jurisdiction)` |
| `tax/registrations.rs` `enable_tx` | Finds "the" row of a pack and jurisdiction, and refuses a second |
| `tax_codes.code` | Unique, and named by the pack template, so two registrations want the same names |
| `registrations.rs` `resolve_account_map` | Every registration is offered the same account numbers |
| `Resolver::rows` | A template name is taken as the code's name |
| `documents/determine.rs`, `draft_tax.rs` | More than one determining registration leaves every line unresolved (`ambiguous_registration`) |
| `documents/issue.rs` series | One active series for a kind, shared by all |
| `documents/gst_facts.rs` | Compares a code with the literal `RCM-OUT` |
| `finance/documents_out/presentation.rs` | Prints the number of the first registration that was enabled |
| `tax/gst.rs` | One working-paper draft for a period |
| `tax/returns/settle.rs` | Compares credit with the books only when the registration is the only one |
| `tax/profile/service.rs` | Saving the tax profile enables or renames "the" registration |

These already work by registration id and need nothing: seller details, scheme, e-invoice and e-way bill files, input credit rules, HSN and classification (the union of the packs), the tax report, returns, filings and settlements. Withholding has one TAN and is unchanged.

### A.2 Codes and accounts are kept apart

A registration has a **code suffix**. The first registration of a workspace has none, so its codes keep the names they have. Each further one has `-` and its state code (`-29`), or state code and entity character (`-292`) when that state is taken. Its codes are `GST18-29`, with the state in their names. A code therefore still names exactly one registration, and everything that reads a code (posting, tax rows, facts, reports, returns) works as it does today.

Each further registration gets its own ledger accounts, `2110-29` beside `2110`, unless the person maps a role to an account of their choice. Credit of one GSTIN cannot pay the tax of another, so their balances have to be seen apart.

Only the India GST pack may be enabled more than once in a jurisdiction. All GSTINs of a workspace carry the same PAN, because a workspace is one legal entity.

### A.3 How a document picks its registration

The seller's own GSTIN decides, and it is settled when the draft is written. With one determining registration nothing below runs. With several, the first of these that says something:

1. the document it corrects or replaces: a note belongs to the GSTIN of its invoice;
2. the registration stated on the draft (`tax_registration_id`; `auto` takes it back);
3. the registration that owns the tax codes the caller typed, when they agree;
4. the registration its number series belongs to: this is the place of business;
5. the workspace's default registration, else the one enabled first.

Determination then runs for that registration alone, with its own home state. A code of another registration is refused (`tax_code_of_another_registration`). When the choice changes on a saved draft, hand-picked codes move to the same code of the new registration.

A sale is never moved to the customer's state to avoid IGST: the place of supply is a fact of the customer, and which registration sells is a fact of the business. So the place of supply does not choose.

Purchases use the same order. A supplier's bill names the GSTIN it was made out to, which the person states; without that the default is taken.

### A.4 Number series

A series may belong to a registration (`tax.registration.assign_series`). When no series is chosen, the issue takes the registration's own active series, else the one that belongs to none. For sales documents, once a workspace has several active registrations, a series that has issued under one is refused for another (`series_of_another_registration`), so each GSTIN keeps its own consecutive numbers.

### A.5 Printing

`documents_out/presentation.rs` takes the seller's number from the registration the document is taxed under, wherever the block is built: at issue, when an older document is captured, in the draft's preview and in a statement. With several GSTINs it also takes that registration's saved name and address. A document that froze another number beside its tax is shown with the GSTIN frozen with the tax. A customer statement shows the registration its documents were issued under, and each of them when there are several. A document that names none shows the default GSTIN, or nothing when the workspace is registered for several taxes. A TAN is never shown.

### A.6 The working-paper draft

A draft may name a registration. With none it is the draft of the period, as today; with one it has its own revisions, and its GSTIN must be that registration's.

### A.7 Storage

`m20261225_000474`: drops the unique constraint; adds `code_suffix` (empty) and `is_default` (true for the rows there are, false for new ones); unique on (`pack_id`, `jurisdiction`, `code_suffix`), on the default, and on the registration number; `commercial_document_series.tax_registration_id`; `gst_draft_revisions.scope` (empty) in its key.

New commands: `tax.registration.set_default` and `tax.registration.assign_series`, both `entity:manage` with `tax:write`, never offered to a model.

### A.8 One registration behaves as before

No suffix, the suggested accounts, no extra read while drafting beyond the one that finds one determining registration, the same series rule, the same printed facts. One thing changes: enabling a pack again under a different GSTIN after the first was used makes a second registration instead of renaming the first, because issued documents carry the old number.

## Part B. Input credit that arrives late

### B.1 The rule

For a GSTR-3B of period Q, the bills considered are Q's own and every **waiting** bill: issued, reported in a filed GSTR-3B, its credit taken by none, its last day not passed. The statement rows considered are those of Q's months and of every earlier month within the time limit, less the rows a filed return has already taken. A bill meets its row by the supplier's GSTIN, number and date, whichever came first.

- A waiting bill that meets an available row is claimed under Q's attestation, in table 4(A)(5) of Q.
- One that meets none is `WAITING_FOR_SUPPLIER`, with the day it must be claimed by.
- A row that was taken once is gone. A second bill with the same supplier number finds nothing and says `credit_already_claimed`.
- A bill a person left out of a claim stays left out until they include it (`excluded: {id: false}`).
- Credit on reverse charge that was not claimed in its month can be claimed the same way.
- Supplier credit notes in a statement imported after its month was filed take credit back in Q.

### B.2 The last day

`claim_by(date)` is 30 November after the financial year (April to March) of the supplier's invoice date. Credit is taken by furnishing a return, so a period can claim a bill only when it ends before that day: the October return is the last for the year before. From three months before it, a waiting bill warns (`credit_time_limit_near`). In the period that contains the day it is named once as lost (`credit_time_limit_passed`). It applies to every bill, not only late ones. An earlier annual return is not known here; the warning says so.

A prepared return that claims credit past its day at the moment of export or filing is refused (`credit_time_limit_passed`), until the bill is left out.

### B.3 Filed returns

A filed GSTR-3B keeps the credit it was filed with, so what arrives later cannot put it out of date. A GSTR-2B may therefore be imported after its month was filed; a review still may not change.

### B.4 What is still decided by a person

- A bill whose credit is only partly settled (some lines not reviewed) claims the settled part once. The rest is named in that return (`credit_unreviewed`) and is not looked for again.
- A bill without the supplier's number waits and is named each time until someone gives the number; it is never matched by guess.
- A supplier invoice that statements list twice, or that two unclaimed bills name, is not claimed until a person sorts it out.

### B.5 Property

Property 23: over any order of bills, statements and filings, each eligible bill's credit is claimed at most once, and it is claimed in the first open return in which a statement lists it within the limit; until then it is shown as waiting, and it is never missing from the return without a word.

## Slices

- [ ] A1 Storage, enable with suffix and accounts, default, resolver names. Written 25 December 2026, awaiting CI
- [ ] A2 A document's registration: choice, guards, corrections, preview. Written, awaiting CI (Property 24, `several_gstins_stay_apart`)
- [ ] A3 Number series and printing. Written, awaiting CI
- [ ] A4 Working-paper draft, settlement comparison, client types; tests without the dropped constraint. Written, awaiting CI; the client's own checks pass
- [ ] B1 Late credit: loader, reconciliation, time limit, Property 23, client types. Written 25 December 2026, awaiting CI; the client's own checks pass
