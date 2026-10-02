# R02 evidence — OSS governance, supply-chain inventory, contributor docs

Worker: documentation lane, session `devin-c39629b17e874bb4b874caed1e70190e`.
Branch `devin/r02-oss-docs` off `finance-os/integration` @ `85bca65`.
Docs-only package — no code, no tests executed (nothing to run); verification
was by reading and by generating the inventory from real lockfiles.

## What was generated

| File | Content |
|---|---|
| `docs/finance-os/oss/dependency-inventory.md` | Full dep+license inventory for `apps/core/Cargo.lock`, `apps/core/tests-container/Cargo.lock`, `apps/desktop/src-tauri/Cargo.lock`, root `package-lock.json` — grouped by canonicalized license expression, generation date + reproduction commands, flagged items table |
| `docs/finance-os/oss/license-decision.md` | Observed license state (no LICENSE file; `UNLICENSED`/absent `license` fields), dependency posture, options A–E, explicit OPEN questions for the owner |
| `docs/finance-os/oss/security-policy.md` | Proposed `SECURITY.md`: supported versions, vuln-reporting channel **placeholder**, in-scope security classes, disclosure policy |
| `docs/finance-os/oss/contributor-guide.md` | Proposed `CONTRIBUTING.md`: prerequisites, verified build/test commands, local-run paths, spec-driven + migration conventions, Finance OS program pointer |
| `docs/finance-os/oss/versioning-and-upgrade.md` | Proposed semver-per-stream policy + self-host upgrade-notes convention per handoff §18 (expand/backfill/verify/activate/contract) |
| `docs/finance-os/oss/public-release-checklist.md` | Release checklist with every unapproved action marked **[BLOCKED]**, sign-off record table |
| `docs/finance-os/proposals/R02/registration.md` | Placement table (SECURITY.md, CONTRIBUTING.md) + deliberately-not-drafted items |

## Inventory method & commands

Per R02 constraints, **no global tooling** (`cargo license`, `license-checker`)
was installed. Licenses were read from the dependency manifests themselves:

```bash
# branch setup
git fetch origin finance-os/integration && git checkout finance-os/integration
git reset --hard origin/finance-os/integration && git checkout -b devin/r02-oss-docs

# vendor every locked crate manifest locally (fetch only — no build)
cd apps/core && cargo fetch --locked
cd tests-container && cargo fetch --locked
cd ../../apps/desktop/src-tauri && cargo fetch --locked

# Python 3 script: parse [[package]] blocks in each Cargo.lock, read
# license/license-file fields from ~/.cargo/registry/src/*/<name>-<ver>/Cargo.toml
# parse package-lock.json "packages" map, read node_modules/<pkg>/package.json
# license fields; ~111 optional platform packages not installed on this Linux
# box (e.g. @esbuild/win32-*) resolved via https://registry.npmjs.org/<pkg>/<ver>
```

Results (unique `name@version`, workspace-internal packages excluded):

| Manifest | Third-party deps | Permissive-family share | Notable |
|---|---|---|---|
| `apps/core/Cargo.lock` | 746 | 737 (~98.8%) | MPL-2.0 ×4, CDLA-Permissive-2.0 ×3, LGPL-option ×2 |
| `tests-container/Cargo.lock` | 711 | 702 | same profile as core |
| `desktop/src-tauri/Cargo.lock` | 429 | 422 | MPL-2.0 ×5 (cssparser/selectors tree) |
| `package-lock.json` | 1,237 (of ~1,650 lock entries) | 1,212 | `node-forge` BSD-3-Clause **OR** GPL-2.0; `caniuse-lite` CC-BY-4.0; `argparse` Python-2.0; MPL ×12 (`lightningcss-*`); all `UNLICENSED`/no-field entries are our own `@finops/*` packages |

Cross-checks performed: `cargo fetch --locked` exited 0 on all three
manifests (lockfiles resolve); zero residual `NO-ASSERTION` in the Rust tree
after fetch; every `UNLICENSED` npm entry verified as a workspace package
(read each `package.json`).

## Verification of doc commands

Every command written in `contributor-guide.md` was verified to exist in the
current manifests: cargo commands per `AGENTS.md`/`baseline.json`;
`tests-container` manifest at `apps/core/tests-container/Cargo.toml`; npm
scripts read from each workspace `package.json` (`lint`, `test`, `build`,
`format`, `typecheck`); `scripts/fetch-ocr-models.sh`,
`scripts/prepare-desktop.sh` present; `docker-compose.yml` services `core` +
`web` with documented env; `rust-toolchain.toml` pins `1.97.1`;
`.npmrc` = `save-exact=true`, `engine-strict=true`.

Corrections applied while writing (candidate mis-statements avoided):

- The environment blueprint's stale note that sibling repo `Py-mono` must be
  checked out at `../Py-mono` for a Cargo path-dep is **not true at this
  commit** — `apps/core/Cargo.toml`/`Cargo.lock` contain no path dep or
  `beyondigital-*` crate. The guide says Py-mono is only needed for the
  *canonical auth service* (external, `127.0.0.1:8001`), with
  `CORE_DEV_AUTH=1` as the documented fallback.
- `apps/web`'s `test` script is `vitest run --passWithNoTests` — documented
  as-is; noted that handoff §22.3 forbids using `--passWithNoTests` to
  manufacture green evidence for Finance OS packages.
- Pre-existing `cargo fmt --check` drift in 8 files (baseline.json
  `known_gaps`) is disclosed in the guide so contributors don't "fix" it in
  unrelated PRs.

## Secrets audit

`rg` sweep of the six new files for credential-shaped values: clean —
docs reference env var names only (`JWT_SIGNING_SECRET`, `GLOBAL_CATALOG_*`,
…). The one base64 literal in `docker-compose.yml`
(`AZURE_STORAGE_ACCOUNT_KEY: dGVzdC1rZXk=` = "test-key") is a documented dev
placeholder in a file we did not touch; flagged in the checklist's
pre-visibility audit item.

## Open questions escalated for the owner

1. **License choice** — A proprietary / B Apache-2.0 or MIT / C AGPL/GPL /
   D dual / E split. *Decision required before any public release.*
2. **Repository visibility** — go public at all, and on what timeline
   (scoped SME release vs later)? Public-without-license grants no rights.
3. **Copyright line** for `LICENSE`/headers (entity + year).
4. **Contributor terms** — DCO vs CLA (CLA needed if dual licensing).
5. **SECURITY contact** — monitored email or GitHub private vulnerability
   reporting; `SECURITY.md` cannot ship with the placeholder.
6. **`node-forge` GPL option** — record that the BSD-3-Clause option is the
   one relied on (standard), or replace the dep.
7. **Scope of `UNLICENSED`** markers in 7 workspace manifests — intended
   "proprietary forever" or just "not licensed yet"?

## Limitations

- License expressions are upstream-declared metadata, not legal findings;
  flagged entries are for owner review, not adjudication.
- Inventory is a point-in-time snapshot of the lockfiles at `85bca65`;
  regenerate after dependency changes.
- No build/test run (docs-only; cold Rust build ≈25–45 min was not needed —
  commands verified by reading manifests/CI instead).
