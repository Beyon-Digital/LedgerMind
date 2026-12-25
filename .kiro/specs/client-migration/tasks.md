# Tasks: client migration

- [x] 0. Vendor formats read; requirements and design
- [ ] 1. Migration 000461
- [ ] 2. Tables: cells, headings, amounts, dates (Properties 5, 6)
- [ ] 3. Tally XML (Property 7)
- [ ] 4. The plan (Properties 1, 2, 4)
- [ ] 5. Store, routes, worker lane beside the pass
- [ ] 6. `setup.import.post` and reversal
- [ ] 7. Database test `tests/client_import_db.rs` (Properties 3, 4)
- [x] 8. `packages/api-client/src/migration.ts` with tests
- [ ] 9. Docs
- [ ] 10. Transaction history (later)

## Progress log

- 2026-12-25: 0 done. No local Rust builds: CI compiles and tests.
- 2026-12-25: 1 to 7 and 9 are written and NOT ticked: no Rust here has been compiled, tested or linted. What was run: migration 000461 applied twice to Postgres 16 with the worker's claims, the row insert and the state rule tried by hand; `cargo fmt --check`; the client's 5 tests, types, lint and format.
- 2026-12-25: not proven against a real export of any product: the vendors' pages have no sample of an exported master file with bills, a Zoho Books export or a QuickBooks report. The first real file of each should be tried on a scratch workspace.
