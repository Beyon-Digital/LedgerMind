# Rust CI and release binaries

`.github/workflows/rust-release.yml` is the release path for the unified Rust
core. It runs on pushes and pull requests only when Rust-core inputs change,
and it also supports an intentional `workflow_dispatch` run.

The workflow builds `apps/core` for `x86_64-unknown-linux-gnu`, then a
successful `main` run commits the stripped binary to:

```text
apps/core/bin/linux-amd64/core
```

The Cargo registry, Cargo git checkout, and repository-root `target/` are
cached under a key containing the full repository name, core release purpose,
runner platform, pinned Rust version, and dependency manifests. Pull requests
restore trusted `main` caches but do not save into the `main` cache namespace.

The core and its canonical RS256/JWKS verifier are self-contained in this
repository. No sibling repository checkout or cross-repository token is
required by the workflow.
