# proposals/ — worker integration fragments

Workers never edit controller-owned surfaces (see `execution-plan.json →
controller_owned_paths`). Instead each task drops its integration fragments in
`proposals/<TASK_ID>/`, which the controller reviews and applies serially.

A fragment set contains, as applicable:

- `migrations/` — candidate SeaORM revision files (IDs assigned by the
  controller via `migrations.json`; leave `__ALLOCATE__` placeholders).
- `registration.md` — exact edits the worker needs on shared surfaces: router
  registration lines, `AppState` fields, module `mod.rs` wiring, capability
  entries, Cargo dependency requests, CI job requests.
- `contract-impact.md` — any contract-version implication, or a statement
  that there is none.
- `evidence.md` — commands run, executed/skipped/failed counts, DB engine,
  race/replay artifacts, known limitations.

The controller integrates, allocates migration IDs, runs dependent
contract/replay checks, and only then marks the task `merged_verified` in
`TASKS.md` + `progress.json`.
