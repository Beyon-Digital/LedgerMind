# Versioning & upgrade policy (proposed)

Status: **proposal** — no versioned releases or tags exist yet (`git tag` is
empty; the only release automation is `desktop-release.yml` on `desktop-v*`
tags and the rolling `core-linux-latest` release that `rust-release.yml`
uploads the Linux binaries to). This records the policy self-hosters and maintainers
should follow once releases are cut; owner approval required via R03.

## Versioning scheme

**Semantic versioning (`MAJOR.MINOR.PATCH`) per artifact stream.** This
monorepo ships several artifacts with different compatibility surfaces; tag
them independently rather than pretending one version covers all:

| Stream | Tag pattern (existing automation) | Versioned artifact |
|---|---|---|
| Desktop app | `desktop-vX.Y.Z` (workflow_dispatch or tag push) | Tauri installers (deb/rpm/AppImage/msi/nsis/dmg) → GitHub Release |
| Core service | proposed `core-vX.Y.Z` | `apps/core` Docker image + Linux `core` and `core-worker` binaries |
| Mobile app | proposed `mobile-vX.Y.Z` (Expo/EAS `app.json` version + buildNumber) | EAS builds |
| npm workspace packages | not published (all `private`) | n/a — do not publish without an owner decision |

Rules:

- Pre-1.0 (`0.x`): minor bumps may break API compatibility; patch bumps must
  not. Call this out in every release note until `1.0`.
- Post-1.0: breaking public-contract changes (`/api/v1`, `/graphql` frozen
  contract, `/api/v2/finance/*` once it lands, MCP tool schemas, env-var
  vocabulary, CLI flags, migration guarantees below) require a MAJOR bump.
- The **frozen GraphQL contract and golden fixtures** are compatibility
  promises: a release that breaks `apps/core/tests/golden/` replay is a
  breaking change by definition, not a bug fix.
- Desktop, mobile, and web clients declare the minimum core version they
  require in their release notes; server declares the minimum client set it
  still serves (the adapter contract in handoff ADR-0008 keeps `/api/v1/*`
  and `/graphql` working during the v2 rollout).

## Upgrade discipline for self-hosters (normative: handoff §18)

Upgrades follow **expand → backfill → verify → activate → contract later**:

1. **Additive only within a release line.** New schema is added as new
   tables/columns and nullable references; existing applied migrations are
   immutable. Tenant template and global-catalog migration IDs are allocated
   centrally (`docs/finance-os/migrations.json`) — never reuse, never edit an
   applied revision.
2. **Migrations run at service boot** via the idempotent `db::bootstrap`
   (global-catalog + per-tenant template inside an outer transaction with
   `SET LOCAL search_path`). Upgrading = deploying the new binary against the
   existing databases; no manual `migrate` command exists or should be
   invented. Operators should check logs for successful bootstrap before
   declaring the upgrade done.
3. **Rollback**: before new financial postings exist, downgrade by running
   the previous binary — additive tables stay in place harmlessly. After
   activation postings exist, rollback stays compatible with their event
   types; never "roll back" by deleting posted rows, truncating live
   projections, or dropping populated financial tables — use forward repair.
4. **Backups**: `pg_dump`/`basebackup` of `global_catalog` + every tenant
   schema (or the `tenant_pool` DB) **plus** the media vault
   (`MEDIA_STORAGE_ROOT` in local mode) before upgrading. A backup that has
   not been restore-tested is not a recovery plan (§18.4). Embedded-PG local
   mode data lives under the `--data-dir` (including `pg/`); back up the
   whole directory while stopped.
5. **No `CREATE INDEX CONCURRENTLY` inside tenant migrations** (they run in
   an outer transaction — §18.3); online index builds go through reviewed
   maintenance windows or a dedicated operator.
6. **Replay ≠ re-execution**: projection rebuilds never re-dispatch
   webhooks/mail/payment intents/AI (§18.2).

## Upgrade notes convention (required in every release)

Each tagged release ships an `UPGRADE` section in its release notes (and a
rolling `UPGRADING.md` once releases exist — to be created by the controller
at first tag). Each entry states:

```text
## core-vX.Y.Z — upgrade from ≥ vA.B.C
- Schema: new tenant_template revisions mNNN–mMMM (additive). Boot applies
  them automatically; tenants activate lazily per <activation mechanism>.
- Operator action: none | backup-then-restart | config change (list vars).
- Breaking (pre-1.0 minor): <none | exact list>.
- Rollback: safe to run previous binary | forward-repair only, do NOT downgrade.
- New env vars / changed defaults: <names only, never values>.
```

Upgrade-note rules:

- **Minimum source version** is always stated; skipping multiple releases in
  one jump is only supported when every intermediate release says so.
- **Feature-gated scope** (ADR-0009): unavailable features return
  `FEATURE_UNAVAILABLE` — never fake an upgrade path for a capability that
  isn't implemented; say it's unavailable.
- **Secrets/DSNs never appear in upgrade notes** — env var names only.
- Migration/upgrade evidence for Finance OS work is recorded per §22.4 in
  `docs/finance-os/proposals/<TASK>/evidence.md` before `merged_verified`.

## Deprecation & compatibility windows

- Public-contract deprecations are announced in upgrade notes with a target
  removal release; removal requires the separate retirement approval in
  §18.1 step 8 ("contract later") — old read/write compatibility is kept
  until callers are migrated.
- Config: new env vars must be optional with documented defaults, or the
  release notes must flag them as required (fail-fast at boot is the
  intended behavior for missing required config).
