# Rust CI and release binaries

`.github/workflows/rust-release.yml` is the release path for the unified Rust
core. It runs on pushes and pull requests only when Rust-core inputs change,
and it also supports an intentional `workflow_dispatch` run.

A manual run can be narrowed, so a branch can be compiled and linted on GitHub
without paying for everything. Pushes and pull requests always run it all, and
only a full run on `main` can publish.

| `suite` | Runs |
|---|---|
| `clippy` | format check for `apps/core`, and clippy for it and `tests-container` side by side |
| `core` | format check, clippy and tests for `apps/core` (no release build) |
| `container` | clippy and tests for `tests-container` |
| `binaries` | the Linux release build only: no format check, lint or test, and it can never publish |
| `all` | everything |

`tests` narrows further with plain `cargo test` arguments:

```bash
gh workflow run rust-release.yml --ref <branch> -f suite=core -f tests='--test accounting_firms_db'
```

`binaries` is for trying a branch on a real server without compiling Rust on
your own machine. Its artifact is named `core-linux-amd64-untested-<sha>`, holds
`core` and `core-worker`, and is kept for 14 days:

```bash
gh workflow run rust-release.yml --ref <branch> -f suite=binaries
gh run download <run-id> --dir out/live-stack/download
```

Then see `docs/finance-os/operations/live-walkthrough.md`.

The core job starts a Postgres and sets `LEDGERMIND_TEST_PG_*`: without a named
host the `tests/*_db.rs` files print a notice and pass without testing anything.

The workflow builds `apps/core` for `x86_64-unknown-linux-gnu`, then a
successful `main` run uploads the stripped binaries to the rolling
`core-linux-latest` GitHub release:

```bash
gh release download core-linux-latest --pattern 'core*' --pattern SHA256SUMS
```

`SOURCE_SHA` on the release names the commit they were built from, and
`SHA256SUMS` verifies them. The files are not executable after download.
The copies under `apps/core/bin/linux-amd64/` are the last ones committed to
git (20 October 2026) and no longer update.

The Cargo registry, Cargo git checkout, and repository-root `target/` are
cached under a key containing the full repository name, core release purpose,
runner platform, pinned Rust version, and dependency manifests. Pull requests
restore trusted `main` caches but do not save into the `main` cache namespace.

The core and its canonical RS256/JWKS verifier are self-contained in this
repository. No sibling repository checkout or cross-repository token is
required by the workflow.
