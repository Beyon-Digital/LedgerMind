# P02 registration — shared-surface needs

None.

The harness is self-contained under the allowed paths
(`apps/core/tests-container/tests/finance_harness*`,
`apps/core/tests/finance_properties*`,
`docs/finance-os/verification/harness*`). No router registration, no
`AppState` fields, no `mod.rs` wiring on controller-owned files, no
capability entries.

## Dependency requests

None — the harness uses only crates already in `tests-container`'s
dev-dependencies (`testcontainers`, `testcontainers-modules`,
`sea-orm`, `tokio` with `sync`, `uuid`, `serde_json`) plus `core_lib`
internals and `std::process::Command` for the `docker info` probe. No new
crate dependencies.

## CI job requests

The No-Docker failure gate is implemented inside the harness
(`finance_harness::docker::require_docker`): a missing engine panics
`FINANCE-HARNESS-BLOCKED` rather than silently skipping. For the mandatory
financial integration job to inherit it, the only CI-side requirement is
running `tests-container` with `SKIP_DOCKER_TESTS` **unset** — the harness
then makes "no Docker" a hard failure by construction. No workflow edits
were made (`.github/workflows/**` is controller-owned); the controller may
want to assert `SKIP_DOCKER_TESTS` is absent for any job it wires to this
harness.
