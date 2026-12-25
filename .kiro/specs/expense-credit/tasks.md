# Tasks: input credit on paid expenses and bank lines

- [ ] 1. `tax/itc.rs`: the default in one constant; short codes leave a rule undecided (1.5, 4.1); Property 2
- [ ] 2. A typed code on a line: draft, stamp, corrections, wire (1.1, 1.2, 1.4)
- [ ] 3. `quick_entry.rs`: item, code and override; one line builder for save and preview (1.3, 2.1, 3.1, 3.2)
- [ ] 4. Previews on the wire (3.x)
- [ ] 5. Bank rules carry an item or code (2.2, 3.3), migration 000414
- [ ] 6. Reads: issued credit, vendor advance (5.x)
- [ ] 7. Client module; Property 1 and database cases
- [ ] 8. Web and mobile forms (their sessions)

## Progress log

- 2026-12-25: tasks 1 to 7 written. **No Rust in them has been compiled, linted or tested**; their boxes stay open until CI passes. Migration 000414 and every new statement ran on Postgres 16 with psql, and the client type-checks, lints and passes its tests.
- 2026-12-25: bill lines had no way to state a code either, only an item. They now take `hsn_sac` when they name no item, because the expense's bill line needed it.
- 2026-12-25: task 1 changes bills. A code that begins a credit rule's code and is shorter than it used to count as not matching, so its tax was claimed.
- 2026-12-25: a typed code decides credit and is frozen for the returns. It does not choose the tax code: on these entries a person states that.
