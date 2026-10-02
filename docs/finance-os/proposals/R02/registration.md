# R02 registration — files for controller placement

R02's allowed paths are `docs/finance-os/oss/*` and
`docs/finance-os/proposals/R02/*` only. The following artifacts are drafted
under `docs/finance-os/oss/` but target root-level conventional paths that
the controller owns. Placement is at controller discretion — and each is
**gated on the owner decisions** noted (see `../oss/license-decision.md` and
`../oss/public-release-checklist.md`); none should land as a side effect of
merging R02's doc tree alone.

| Draft (in this PR) | Proposed target | Gate before placement |
|---|---|---|
| `docs/finance-os/oss/security-policy.md` | `SECURITY.md` (repo root) | Owner supplies vuln-reporting channel (placeholder `__OWNER_SECURITY_CONTACT__`) or enables GitHub private vulnerability reporting |
| `docs/finance-os/oss/contributor-guide.md` | `CONTRIBUTING.md` (repo root) | Owner decides repo visibility / whether outside contributions are accepted |

Suggested but **not** drafted (no content committed — noted for the
controller's later package work):

- `README.md` at root — the repo has none; a public release wants one, and
  its content depends on the license/visibility decision.
- `LICENSE` — **explicitly not drafted**; §19.4 forbids inventing a license.
  Owner chooses per `license-decision.md`.
- `UPGRADING.md` — to be created at the first release tag per the convention
  in `versioning-and-upgrade.md`.
- `CODE_OF_CONDUCT.md`, issue/PR templates — checklist items pending
  visibility decision.

No migration files, router/`AppState`/module wiring, Cargo dependency
requests, or CI changes are needed from R02 — no `migrations/` or
`contract-impact.md` is attached; there is **no contract impact** (docs only).
