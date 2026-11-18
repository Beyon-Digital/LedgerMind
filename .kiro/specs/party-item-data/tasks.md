# Party and item data tasks

Order: spec, then five PRs, each its own branch off `main`, local gate before every push. Tick a box only with its proof.

- [x] 0. Spec (requirements, design, tasks).
- [x] 1. PR 1, full party record (1.1 to 1.6): in-place address/channel edit, terms link migration (157), party detail read, record page and editors, terms from the same screen. Tests: P1, P2 (`tests/party_item_data_db.rs`, shared with the container suite), 14 web tests, screenshots 1280 light/dark, 375 dark, dialog 1280 dark. DONE 2026-11-19.
- [ ] 2. PR 2, commercial fields and validators (2.1 to 2.4): migration, `validate.rs`, state derivation, mismatch warnings, UI. Tests: P3, P4, P5.
- [ ] 3. PR 3, correction (3.1 to 3.9): duplicates, merge and alias, reactivate, clearing, no import on load, canonical-only list. Tests: P6 to P11.
- [ ] 4. PR 4, bulk (4.1 to 4.5): CSV preview and commit, bulk edit. Tests: P12, P13.
- [ ] 5. PR 5, item master (5.1 to 5.5): links, HSN/SAC, tax category, item on lines. Tests: P14, P15.
- [ ] 6. Reach decisions for every new command (6.1) once `finance/copilot/reach/decisions.rs` is on `main`; regenerate the catalog. Test: P16.

## Progress log

- 2026-11-19 — Spec written after reading the roadmap, `master_data/{parties,service,types,digest}.rs`, the contacts list read and the web contacts page. Findings: attribute ids derive from the command id, so every edit adds a row (fix: update by id); `payment_terms` has no party link; `parties.status` CHECK means merge = INACTIVE plus alias; `schema_diff.rs` pins the extra-table list; `commercial_lines_v2` already has `catalog_item_id`. The reach decisions file (Phase 2b) is not on `main` yet; the rows are added when it lands.
- 2026-11-19 (later) — PR 1 built and gated locally. New: migration `m20261119_000157_party_terms_link` (`parties.default_payment_terms_id`), `address_id` / `channel_id` on party update inputs (edit in place, one primary per kind), `get_party` returns terms and attribute ids, record page `/app/tools/{customers,vendors}/:id` with details, contact, address, tax number and bank sections; the contact list opens the record and creating a party lands on it. Verified: clippy (core and tests-container) clean, counted default suite 446 executed 0 failed, 3 DB cases green on a private Postgres 16, web lint/tsc/prettier clean and 620 tests pass. Reach decisions for the commands are not needed in this PR (no new command); `finance/copilot/reach` is not on `main` yet. Container-suite result is recorded in the pull request.
