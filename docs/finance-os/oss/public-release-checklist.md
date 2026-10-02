# Public-release readiness checklist

Checklist for taking `Beyon-Digital/LedgerMind` (or any scoped release) public,
mapped to handoff §19.4 and the R03 release gate (§22.1). Every item that
requires owner authorization is marked **[BLOCKED — owner approval]** until
the owner signs off; nothing on this list has been executed by R02.

Legend: `[ ]` open · `[x]` done (as of 2026-10-02) · **[BLOCKED]** needs
explicit owner approval · **[N/A]** not applicable yet.

## 1. License & legal (§19.4 — owner-only)

- [x] Dependency/license inventory exists — `dependency-inventory.md`
      (746 + 711 + 429 crates, 1,237 npm pkgs; ~98% permissive).
- [x] License decision record drafted — `license-decision.md`.
- [ ] **[BLOCKED]** Owner chooses the project license (options recorded in
      `license-decision.md`: proprietary / Apache-2.0 / MIT / AGPL / dual /
      split).
- [ ] **[BLOCKED]** Add `LICENSE` at repo root with the owner-supplied
      copyright line; set `license` fields in `Cargo.toml`s and
      `package.json`s; replace `UNLICENSED` markers deliberately (not
      automatically — §19.4 forbids inventing or auto-replacing it).
- [ ] **[BLOCKED]** Decide inbound contributor terms (DCO vs CLA) if external
      contributions will be accepted; required in practice if dual licensing.
- [ ] Assemble NOTICE/attribution bundle for redistributed artifacts
      (desktop installers embed ~429 compiled crates; Apache-2.0/MIT/BSD/MPL/
      CDLA notices). Review the flagged list in `dependency-inventory.md`.

## 2. Repository visibility (§19.4 — owner-only)

- [ ] **[BLOCKED]** Owner authorizes flipping the repo public (or it stays
      private and this checklist is moot — `license-decision.md` open Q2).
- [ ] Before flipping: audit git history for secrets/DSNs (compose files
      carry only documented dev placeholders today — verify no real values
      were ever committed; `git log -p` sweep or trufflehog run).
- [ ] Decide whether `.kiro/` specs, `docs/finance-os/` program docs, and
      `docs/finance-os/proposals/` internals are public material — they are
      in the tree and will be visible.
- [ ] Confirm no private infrastructure details leak: `docker-compose.yml`
      references shared local dev containers/ports only — acceptable, but the
      auth-service origin (`127.0.0.1:8001`) and audience strings become
      public knowledge. Judge whether that is fine.

## 3. Publishing (§19.4, R02 "no automatic publishing" — all BLOCKED)

- [ ] **[BLOCKED]** crates.io publish — no crate is publish-ready
      (no `license` fields, workspace crates unpublished by design).
- [ ] **[BLOCKED]** npm publish — every workspace package is `"private":
      true`; publishing requires flipping that plus an owner decision.
- [ ] **[BLOCKED]** Docker image push to a public registry — `apps/core/
      Dockerfile` builds locally only; no registry wiring exists.
- [ ] **[BLOCKED]** EAS/app-store distribution of `apps/mobile` —
      `development`/`preview`/`production` profiles exist in `eas.json`, but
      store listing is a separate owner action.
- [x] Desktop GitHub Releases exist as a mechanism (`desktop-release.yml`,
      `desktop-v*` tags) — usable only once repo visibility is decided;
      releases on a private repo reach nobody anyway.

## 4. Self-hostability (§19.4 — "core accounting works without paid AI or SaaS")

- [x] Local PostgreSQL + local media + mock copilot provider documented
      (`contributor-guide.md`; `COPILOT_LM_PROVIDER=mock`, `MEDIA_STORAGE_
      BACKEND=local`, dockerized-PG dev path).
- [x] Build/test/self-host commands verified against current manifests —
      `contributor-guide.md`.
- [ ] **[N/A — owner scope]** Hosted/managed deployment modes — only
      local/self-hosted is claimed (§19.3); do not advertise multi-instance
      worker safety until P08 fencing is proven.
- [ ] Backup/restore + upgrade rehearsal evidence — owned by R01
      (`docs/finance-os/operations/*`), prereq for the scoped SME release.
      Recorded here because §19.4 requires documented backup/restore before
      public self-host guidance.

## 5. Security posture before public release

- [x] Proposed `SECURITY.md` written — `security-policy.md`.
- [ ] **[BLOCKED]** Owner supplies the vulnerability-reporting channel
      (`__OWNER_SECURITY_CONTACT__` placeholder) or enables GitHub private
      vulnerability reporting; without it `SECURITY.md` must not ship.
- [ ] Confirm `CORE_DEV_AUTH=1` dev-auth cannot be reached in any shipped
      configuration (refused when `AUTH_SERVICE_ISSUER_URL` is set — keep
      that gate; document for operators).
- [ ] Threat model write-up — §19.4 lists it as required; P05 (authorization
      linearization) supplies its core content once implemented. **[BLOCKED
      on P05]** — the checklist keeps it open.
- [x] No secrets/DSNs in the new public-ready docs (R02 acceptance: env var
      names only — verified by review, see `proposals/R02/evidence.md`).

## 6. Governance & support

- [ ] `CONTRIBUTING.md` placed at root — content ready in
      `contributor-guide.md`; **[BLOCKED]** on license decision (its "PRs are
      draft" + spec conventions are license-neutral, but a contributing guide
      implies accepting outside PRs — a public-repo concern).
- [ ] Code of conduct decision — none exists; standard public-repo artifact.
      **[BLOCKED]** owner picks (e.g. Contributor Covenant) or defers.
- [ ] Issue/PR templates + support boundaries ("what we support" statement:
      self-hosted `main` only, no SLA) — draft once visibility is decided.
- [x] Versioning & upgrade policy proposed — `versioning-and-upgrade.md`;
      first release tag creates `UPGRADING.md` per its convention.

## 7. Live-provider activation (§19.4, §23 — hard blocks)

- [ ] **[BLOCKED]** No live payment authority / real PSP connectors — K04 is
      sandbox-contracts-only; live money movement needs explicit owner
      authorization (§23 non-negotiable exclusions).
- [ ] **[BLOCKED]** Live AI providers (`azure_openai`) in any shipped default
      config — mock provider stays the only default; enabling live providers
      is an operator decision with their own credentials.
- [ ] **[BLOCKED]** Jurisdiction/statutory tax profiles — only reviewed
      profiles may be advertised; unmapped profiles stay disabled.

## Sign-off record (to be filled by the owner)

| Decision | Approver | Date | Evidence/link |
|---|---|---|---|
| License choice | — | — | — |
| Repository visibility | — | — | — |
| SECURITY contact channel | — | — | — |
| Package publishing | — | — | — |
| Scoped SME release (after G02+R01+R02) | — | — | R03 review record |
