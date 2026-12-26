# Tasks: input credit on paid expenses and bank lines

- [ ] 1. `tax/itc.rs`: the default in one constant; short codes leave a rule undecided (1.5, 4.1); Property 2
- [ ] 2. A typed code on a line: draft, stamp, corrections, wire (1.1, 1.2, 1.4)
- [ ] 3. `quick_entry.rs`: item, code and override; one line builder for save and preview (1.3, 2.1, 3.1, 3.2)
- [ ] 4. Previews on the wire (3.x)
- [ ] 5. Bank rules carry an item or code (2.2, 3.3), migration 000414
- [ ] 6. Reads: issued credit, vendor advance (5.x)
- [ ] 7. Client module; Property 1 and database cases
- [ ] 8. Web and mobile forms (their sessions)
- [ ] 9. Expense claims (6.x), migration 000475; Property 3 (DB). Written, awaiting CI

- [ ] 10. The supplier's invoice behind a claim's line (7.x), migration 000477; Property 25 of `india-gst-returns` (unit), `a_claims_credit_is_claimed_like_a_bills` (DB). Written, awaiting CI

## Progress log

- 2026-12-25: tasks 1 to 7 written. **No Rust in them has been compiled, linted or tested**; their boxes stay open until CI passes. Migration 000414 and every new statement ran on Postgres 16 with psql, and the client type-checks, lints and passes its tests.
- 2026-12-25: bill lines had no way to state a code either, only an item. They now take `hsn_sac` when they name no item, because the expense's bill line needed it.
- 2026-12-25: task 1 changes bills. A code that begins a credit rule's code and is shorter than it used to count as not matching, so its tax was claimed.
- 2026-12-25: a typed code decides credit and is frozen for the returns. It does not choose the tax code: on these entries a person states that.
- 2026-12-25: task 9 written, not compiled or tested. A coded claim line used to add its tax on top of the receipt's amount, so the employee was owed more than was claimed and approved. The amount now includes the tax, as on a paid expense. A claim approved before this change with a tax code is refused when it posts (`tax_code_changes_total`) and has to be registered again.
- 2026-12-25: a claim does not hold the supplier's GSTIN, invoice number or date, so its tax cannot meet a row of GSTR-2B. The credit is posted and shown, but a prepared GSTR-3B does not claim it.
- 2026-12-25: task 10 written, not compiled or tested. The gap above is closed: a claim's line can carry its supplier's invoice, and a GSTR-3B compares each such invoice as it does a bill. The builder version is 7, so every open return is prepared again. An invoice paid partly by the employee and partly by card is on two bills of one claim and so counts as carried twice: neither claims it.
