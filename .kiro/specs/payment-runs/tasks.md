# Tasks: payment runs

- [x] 1. Spec; pointer from the suite spec
- [ ] 2. File writers with unit tests, properties 3 and 4, and the `pain.001` schema fixture (2.3, 2.4)
- [ ] 3. Migration 000410; intent edges; `intents::verify_and_consume` (1.x, 2.2)
- [ ] 4. Create, remove line, cancel, export, download, paying-account details (1.x, 2.x)
- [ ] 5. `guard.rs` at every path that clears a bill (3.1)
- [ ] 6. Confirming and returning (3.2 to 3.6)
- [ ] 7. Reads `run_candidates`, `list_runs`, `get_run`; `payment_suggestions` on the review queue
- [ ] 8. Authority, person-only guard, floor, gate exclusions, AI decisions, ADR-0011 amendment (2.1, 4.1)
- [ ] 9. `tests/payment_runs_db.rs`: properties 1, 2 and 5 and the examples
- [x] 10. `packages/api-client/src/payment-runs.ts` with tests
- [ ] 11. Web and mobile screens (the web session)

## Progress log

- 2026-12-25: tasks 2 to 9 are written but NOT ticked: from this point Rust is compiled and tested only on CI. What is known: the library type-checked once (`cargo check --lib`) before later edits (the shared person guard, `InstrPrty`, the vault capability report, `bill_already_being_paid`); no test module has been compiled. All 82 tenant migrations applied to Postgres 16 with `psql`, all 39 SQL statements of `payment_runs` and `banking/rules` prepared against that schema, and the table guards were walked by hand in SQL. `xmllint` accepts a hand-written sample against the schema fixture and refuses a broken one.
- 2026-12-25: task 10 done: 6 tests, types, lint and format pass.
- The schema fixture's element order and facets were compared with the ISO schema copy published in the open-source package python-sepaxml. ANZ's India guide was read for the comparison in design.md.
- 2026-12-25: added the read `payments/list_waiting`: payments in exported files that no statement line has confirmed, each with the lines that could confirm it. It uses the matcher of `review_queue`, so both sides offer the same pairs. Written, not compiled or tested.
