# Tasks: enterprise controls

- [x] 0. Requirements and design
- [ ] 1. Migrations 000038, 000039, 000453, 000454
- [ ] 2. Custom roles: resolver, routes, members, invitations, firms (Properties 1 to 4)
- [ ] 3. Duty-conflict report (Property 5)
- [ ] 4. Exports: files, worker lane, routes (Property 7)
- [ ] 5. API keys (Property 6)
- [ ] 6. Webhooks: queue, signing, delivery lane, routes (Properties 8, 9)
- [ ] 7. Database test `tests/enterprise_controls_db.rs`
- [x] 8. `packages/api-client/src/enterprise.ts` with tests
- [ ] 9. Docs

## Progress log

- 2026-12-25: 0 written. No local Rust builds: CI compiles and tests.
- 2026-12-25: 1 to 9 are written. 1 to 7 are NOT ticked: no Rust here has been compiled, tested or linted. What was run: the four migrations applied twice to Postgres 16, with the role guard, the trigger (one delivery per receipt that succeeds, none for one that fails), claiming, finishing and the export statements tried by hand; `cargo fmt --check`; the client's 7 tests, types, lint and format.
- 2026-12-25: added after review, not compiled either: webhooks are sent beside the pass, keys have a rate (Property 10), and content checks cannot be turned on for a provider that is missing, off or without a key.
- 2026-12-25: 3.7 (branch `claude/security-fixes`): formula text in exports is guarded and can be read back exactly. Property 7 widened. Not compiled or run yet: CI decides.
