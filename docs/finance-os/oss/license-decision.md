# License decision record — LedgerMind

Status: **DECIDED — Apache-2.0 (2026-10-04, owner: Jainam)**. License file added
at repo root, `NOTICE` carries `Copyright 2026 Beyon Digital`, license fields set
in all Cargo.toml/package.json manifests (`UNLICENSED` markers replaced). Repo
stays PRIVATE for now — visibility flip remains an owner action. Contributor
terms: DCO sign-off (inbound=outbound). Security contact: security@beyondigital.in
(SECURITY.md placed at root).

Generated: 2026-10-02 (worker R02, `devin/r02-oss-docs`).

## Current state (observed, not assumed)

| Surface | State observed |
|---|---|
| Root `LICENSE*` / `COPYING` / `NOTICE` files | **Absent** — no license file anywhere in the repo |
| `package.json` (root) | `"private": true`, **no `license` field** |
| Workspace npm packages | `@finops/web`, `@finops/ui`, `@finops/ui-native`, `@finops/config`, `@finops/api-client`, `@finops/design-tokens`, `@finops/icons` declare `"license": "UNLICENSED"` + `"private": true`; `@finops/mobile`, `@finops/desktop`, `@finops/core` (npm shim) have **no license field**, `"private": true` |
| `apps/core/Cargo.toml` (+ `tests-container`, `migrations/*`, `apps/desktop/src-tauri`) | **no `license` field**; crates are not published to crates.io |
| Repository visibility | Private (assumed — this repo has never been public; not changed by this task) |
| Published artifacts | None found: no crates.io publishes, no npm publishes (`.npmrc` has `audit=false`, all packages private), CI publishes only a binary commit back to `main` and tag-triggered desktop bundles to GitHub Releases |

**Legal effect of the current state:** with no license file and `UNLICENSED`
markers, all code is default copyright / all-rights-reserved. External use,
modification, or redistribution is not granted. Making the repository public
without adding a license publishes the code but still grants no rights to
anyone else.

## Third-party posture (from `dependency-inventory.md`)

- ~98% of third-party dependencies are permissive (MIT/Apache-2.0/BSD/ISC/
  Zlib/Unlicense/CC0 family).
- Weak copyleft: MPL-2.0 in 4–5 Rust crates and 12 npm platform binaries
  (file-level copyleft — fine for proprietary use if MPL-covered files are
  not modified).
- One GPL-family string: `node-forge@1.4.0` as `(BSD-3-Clause OR GPL-2.0)` —
  permissive option available.
- Data/legacy licenses: `caniuse-lite` (CC-BY-4.0), `argparse` (Python-2.0),
  `webpki-roots` (CDLA-Permissive-2.0).
- No dependency *requires* the project itself to be open-sourced. Nothing
  blocks either a proprietary or an OSS outcome.
- If binary/desktop redistribution ships, NOTICE-style attribution for
  Apache-2.0/MIT/BSD deps and the MPL/CDLA files should be assembled — none
  exists today.

## Options for the owner

| Option | Effect | Fit notes |
|---|---|---|
| **A. Stay proprietary / all-rights-reserved** | Keep private (or public source-available, no OSS grant). Optionally drop misleading `UNLICENSED` strings only if a proprietary `LICENSE`/`NOTICE` is added. | Zero license work; incompatible with the handoff's OSS-readiness goal of community use. |
| **B. Permissive OSS — Apache-2.0 or MIT** | Add `LICENSE` at root, set `license` fields, keep `private` on unpublished packages where desired. Apache-2.0 adds patent grant + NOTICE mechanics; MIT is simpler. | Matches the ~98%-permissive dependency tree; the dominant option for infra/fintech OSS. Apache-2.0 is the usual choice when a patent grant matters. |
| **C. Copyleft — AGPL-3.0 (or GPL-3.0)** | Network-use copyleft; service providers must offer source. | Protects against hosted-service appropriation; reduces commercial adoption; conflicts with embedding `apps/core` in the proprietary desktop/mobile apps unless those are also copylefted or dual-licensed. **Requires care with the Tauri desktop bundle** (AGPL code distributed in a binary propagates obligations to the bundle). |
| **D. Dual license (e.g. AGPL-3.0 + commercial)** | OSS for community, commercial for embedders. | More administration (CLA/CAA recommended); viable only if all contributors sign over or license rights — no contributors exist yet, so starting now is cheapest it will ever be. |
| **E. Split licensing** | Core libs under one license, apps under another. | Higher overhead; the monorepo makes per-directory licensing confusing for contributors. |

## Open question for the owner — DECIDE

1. **License choice:** A / B (Apache-2.0 vs MIT) / C / D / E — or remain
   unlicensed? This is the gating decision for any public release.
2. **Visibility:** is making `Beyon-Digital/LedgerMind` public intended at
   all, and if so, on what timeline (e.g. after the scoped SME release in
   R03, or earlier)? Public-without-license is also a valid interim state
   but grants users no rights — say so explicitly if chosen.
3. **Copyright holder / attribution line** for the `LICENSE` file and
   headers (entity name + year to use, e.g. "Beyon Digital" vs personal).
4. **Contributor terms:** none today. If contributions will be accepted,
   choose inbound=outbound (DCO sign-off) vs a CLA, especially if dual
   licensing (option D) is contemplated.
5. **Downstream touch-points if a license is chosen** (do not perform —
   listed for the decision record): add `LICENSE`, set `license` in
   `Cargo.toml`s and `package.json`s, remove/replace `UNLICENSED` markers,
   add NOTICE/attribution bundle for the desktop release artifacts.
6. **Scope of `UNLICENSED` strings:** they currently say "no rights
   granted" in seven package manifests — confirm whether that was intended
   as "proprietary forever" or merely "not licensed yet".

## What this task deliberately did NOT do

- Did not add/choose a license, change `UNLICENSED` markers, or touch
  `license` fields.
- Did not change repository visibility, publish packages, or alter CI.
- Did not produce legal advice; §19.4 assigns this decision to the owner.
