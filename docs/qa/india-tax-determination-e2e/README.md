# Automatic tax determination: end-to-end run in a browser (5c slice 11)

Run on 20 November 2026 against a local stack, for `.kiro/specs/india-tax-determination`
(slice 11, task 11.2). A new India workspace, a home GSTIN in Maharashtra, three
invoices with no tax code chosen anywhere, a backdated invoice across the
22 September 2025 rate window, a bill from a Karnataka supplier, a credit note, and
the `tax/report` read per registration compared with the line-tax rows and the
journal. Everything below was done in the browser unless it says otherwise.

## What was proven

1. **Setup.** Saving the tax profile with "India — Goods and Services Tax · v2026.2.0"
   and GSTIN `27ABCPK1234F1Z5` turned the registration on ("Tax profile saved and its
   registration is on") on the newest bundled version, so determination is engaged
   from the first document: `tenant_tax_registrations` holds one active `in-gst`
   `2026.2.0` row, `account_map` carries the input accounts 1410, 1420 and 1430, and
   `tax_codes` holds the 13 India codes. The item screen suggested `gst-0`, `gst-5`,
   `gst-18` and `gst-40` for the category field (the datalist), and the item
   `CONSULT-18` (SAC 998314, `gst-18`) was created from it.
2. **Maharashtra customer (intra-state).** An invoice for `Pune Textiles Pvt Ltd` (GSTIN
   `27…`) with the item and no tax code read "Place of supply: Maharashtra (27), from the
   GSTIN", "Tax worked out for 20 Nov 2026", `GST18 · CGST 9% + SGST 9% · Tax INR
   1800.0000`, "Set from item and place of supply", and totals CGST 900.0000, SGST
   900.0000, total due 11800.0000. It issued as INV-1; its two line-tax rows are
   `DETERMINED`, `intra_state`, place `27`, `OUTPUT`, jurisdiction `IN`, pack
   `2026.2.0`, HSN/SAC `998314`, category `gst-18`, stamped with the registration.
3. **Karnataka customer (inter-state).** The same item for `Bengaluru Brewing Co`
   (GSTIN `29…`): "Place of supply: Karnataka (29), from the GSTIN", `IGST18 · IGST 18%
   · Tax INR 1800.0000`, issued as INV-2 with one `IGST` row.
4. **Backdated invoice resolved through "Review tax for <date>".** The item
   `SUPPORT-12` is in the retired `gst-12` slab. Drafted today it read "Choose a tax code
   for this line. No tax code is in force for it on the tax date." Changing the tax date
   to 14 Aug 2025 (inside the 12% window, which ended 21 Sep 2025) made it `GST12 ·
   CGST 6% + SGST 6% · Tax INR 600.0000`. Issuing it today was refused with a sentence,
   not a token: "Line 1's tax for 20 Nov 2026 can no longer be worked out automatically
   (it was CGST 6% + SGST 6%). Review the tax for that date before issuing." and a
   button "Review tax for 20 Nov 2026". The button moved the tax date to the issue date,
   said "Tax is now worked out for 20 Nov 2026. Check each line below, then issue the
   invoice.", and left the line unresolved. Choosing `GST18` in the dialog showed
   "Chosen by you" with tax INR 900.0000, and the invoice issued as INV-3 (rows
   `MANUAL`).
5. **Bill from a Karnataka supplier.** `Karnataka Print Supplies` (GSTIN `29…`), item
   `DESIGN-18`, 8000.00: registered with `IGST18 · IGST 18% · Tax INR 1440.0000`, the
   Tax by line section read-only ("This bill is registered. To change its tax, cancel
   it and enter it again."), submitted, approved and posted as BILL-1. Its journal is
   debit 1430 Input IGST credit 1440.0000, debit 6000 8000.0000, credit 2000
   9440.0000: input tax went to the credit account, not the payable account.
6. **Credit note.** "Change this invoice" on INV-2, "Issue a credit note": CN-1 for the
   full amount. Its tax row is `IGST18`, `ORIGINAL`, `OUTPUT`, 1800.0000, and its journal
   debits 2130 IGST payable 1800.0000.
7. **The report matches the books to the paisa.** `GET /api/v2/finance/reads/tax/report`
   for 2026-04-01 to 2026-12-31, for the registration and for no filter (the same
   rows, as there is one registration; an unknown registration id reads empty):

   | Code | Taxable base | Collected | Paid | Line-tax rows it equals |
   | --- | --- | --- | --- | --- |
   | `GST18` | 15000.0000 | 2700.0000 | 0.0000 | INV-1 900 + 900, INV-3 450 + 450 |
   | `IGST18` | 8000.0000 | 0.0000 | 1440.0000 | INV-2 1800 less CN-1 1800, BILL-1 1440 |

   Totals: collected 2700.0000, paid 1440.0000, net payable 1260.0000. The journal
   agrees account by account: 2110 CGST payable 1350.0000 credit, 2120 SGST payable
   1350.0000 credit, 2130 IGST payable 1800.0000 debit and credit (net 0.0000), 1430
   Input IGST credit 1440.0000 debit. The line-tax rows' `book_tax_amount` add up to
   6300.0000 on the output side (INV-1, INV-2, INV-3 and the credit note CN-1, whose
   row reduces the total) and 1440.0000 on the input side. That is the report's
   2700.0000 collected plus 1800.0000 twice, once for INV-2 and once for its credit
   note, which cancel.

## Screenshots

The pane's captures are 800 wide (the 1280px ones are scaled) and native size for 375px.

| File | What it shows |
| --- | --- |
| `01-tax-profile-saved-registration-on-1024-light.jpg` | Tax profile saved, "its registration is on", rule engine `in-gst · 2026.2.0` |
| `02-items-with-india-category-1024-light.jpg` | The item list with `CONSULT-18 · SAC 998314 · gst-18` |
| `03-maharashtra-invoice-cgst-sgst-1280-light.jpg` | Review: place of supply from the GSTIN, `GST18`, CGST and SGST in the totals |
| `04-maharashtra-invoice-issued-1280-light.jpg` | INV-1 issued |
| `05-karnataka-invoice-igst-1280-light.jpg` | Review: Karnataka, `IGST18` |
| `06-legacy-rate-item-unresolved-today-1280-light.jpg` | `gst-12` item today: "Choose a tax code for this line" |
| `07-change-tax-date-dialog-1280-light.jpg` | The tax date dialog set to 14/08/2025 |
| `08-backdated-gst12-for-14-aug-2025-1280-light.jpg` | `GST12` determined for 14 Aug 2025 |
| `09-issue-refused-review-tax-for-issue-date-1280-light.jpg` | The refusal in words and "Review tax for 20 Nov 2026" |
| `10-after-review-choose-a-tax-code-1280-light.jpg` | After the button: worked out for 20 Nov 2026, line unresolved |
| `11-choose-a-tax-code-dialog-1280-light.jpg` | The Choose dialog |
| `12-choice-list-offers-lapsed-codes-before-fix-1280-light.jpg` | The defect found: the list offered `GST12` and `GST28`, lapsed on 21 Sep 2025 |
| `13-lapsed-code-refused-in-words-1280-light.jpg` | Picking `GST12` was refused in words: "Tax code GST12 on line 1 was not in force on 20 Nov 2026." |
| `14-chosen-by-you-gst18-1280-light.jpg` | `GST18` "Chosen by you", tax 900.0000 |
| `15-backdated-invoice-issued-1280-light.jpg` | INV-3 issued |
| `16-bill-registered-tax-read-only-1280-light.jpg` | Bill review, registered: tax read-only with the sentence |
| `17-bill-posted-1280-light.jpg` | BILL-1 posted |
| `18-credit-note-issued-1280-light.jpg` | CN-1 issued for INV-2 |
| `19-review-tax-section-375-light.jpg`, `20-review-tax-section-375-dark.jpg` | The Tax by line section and totals at 375px, a determined and an unresolved line |
| `21-review-tax-section-1280-dark.jpg`, `22-choose-a-tax-code-dialog-1280-dark.jpg` | The same section and the Choose dialog at 1280px in dark |
| `26-choice-list-follows-the-tax-date-after-fix-1280-light.jpg` | After the fix: the list offers the codes in force on 20 Nov 2026 (`GST40` and `GST5`, no `GST12` or `GST28`) and "No tax" |
| `23-…`, `24-…`, `25-…` | Defects of the surrounding product, described below |

Not captured: the bill review at 375px and in dark, the registrations screen's Update
dialog (captured in the slice 9 entry of the progress log), and every native screen.

## Defects found

1. **Fixed: the Choose dialog offered codes that lapsed before the tax date.** The
   preview read's `other_codes` listed every active code of a determining registration,
   so for a 2026 tax date the dialog offered `GST12`, `GST28` (retired 21 Sep 2025) and
   the same for `IGST12` and `IGST28`. Saving one was refused (requirement 3.5), in
   words, so nothing wrong could post, but the screen offered what it then refused.
   `other_codes` now lists only codes in force on the draft's tax date, by the same
   window rule the save uses (`in_force_on`, shared with `ensure_code_usable`), so
   `GST40` is offered from 22 Sep 2025 and `GST12` only up to 21 Sep 2025. Test: the
   draft preview case in `tests/support/tax_determination_cases.rs`
   (`draft_preview_reads_back_what_was_settled`), which fails without the filter.

## Observed, not changed

1. **A new workspace cannot issue its first document.** After onboarding, the first
   Issue ended on `[FEATURE_UNAVAILABLE] command:feature_unavailable:no_active_series:INVOICE
   (501)` (`23-…`) and, once a series existed, on `[DEPENDENCY_UNAVAILABLE]
   command:role_unmapped:AR_CONTROL:INR (503)` (`24-…`): onboarding creates the chart and
   the periods but no document series and no account-role mappings, and both refusals
   reach the screen as raw tokens. This is outside 5c (it is the Phase 1 first-hour
   path); the run created the four series (`commercial.document_series.upsert`) and
   mapped the six roles (`commercial.account_role.map`, AR 1100, AP 2000, revenue 4000,
   expense 6000, tax payable 2100, tax receivable 1400) with the REST commands, then
   issued from the browser. The workspace stays `SEEDED` in `legal_entity_profile`;
   issuing did not need it to be `ACTIVE`.
2. **The review page's lines table is clipped at 375px with five-digit amounts**
   (`25-…`). `table.lm-lines` is 33px wider than its card, so `main` scrolls sideways
   and the Amount column is cut off. The table is the earlier `usable-core` one, not the
   tax section, which fits (`19-…`, `20-…`). A CSS-only fix that scrolls the table inside
   the card hides the Amount column, so it was not applied; it needs a stacked row
   layout for narrow screens.
3. The lines table writes money as `₹10000.0000` while the totals below it write
   `INR 10000.0000`.
4. The tax report has no screen: it is a read, by design (task 7.x of the spec).

## The stack

No Docker and no auth service were used for the application.

- PostgreSQL 16 (Homebrew) in a private cluster with `max_locks_per_transaction=2048`,
  databases `global_catalog` and `tenant_pool`, listening on loopback only.
- The hosted `core` binary built from this branch with `--features ocr`, with
  `CORE_DEV_AUTH=1`, `COPILOT_LM_PROVIDER=mock`, local media storage, a
  `JWT_SIGNING_SECRET` and `CORE_CORS_ORIGINS` naming the web origin. `core` binds
  `0.0.0.0:8000` with no override and port 8000 was in use, so a throwaway
  `DYLD_INSERT_LIBRARIES` library that rewrites that one `bind` to `127.0.0.1:18000`
  was used (nothing in the repository changed for this).
- `npx vite --port 5198` in `apps/web` with `VITE_API_URL` set to the core. Sign-in used
  the development email seam (any email, any six digits); onboarding created "Aster
  Studio India" (India, INR, financial year from April). The browser's token was
  re-minted for the new workspace through `/dev/token` because the seam signs in to the
  tenant that existed when the page loaded.
- Setup by REST as the signed-in dev user: the four document series, the six role
  mappings, three parties (`commercial.party.create` with a GSTIN and a billing address
  each), two catalog items, and one draft with two lines used for the 375px and dark
  captures. Everything else, including the tax profile, an item, three invoices, the
  bill, the credit note and every refusal, was done in the browser.
- The stack was stopped when the run ended.

## What was not run

- Native screens (no simulator access in this session): the phone invoice review of
  slice 8 is covered by jest (`invoice-review-tax.test.tsx`) only.
- A chat run that drafts an invoice with a model: the stack used the mock provider; the
  AI draft tools are covered by `finance_copilot_reach_tools.rs` and
  `copilot_evals.rs`.
