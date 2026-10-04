# Secret & credential rotation checklist

Normative basis: handoff §19.2 (secrets opaque in events/logs, redacted
telemetry, encryption-key rotation protected), §19.3 (readiness never
exposes DSNs), AGENTS.md (`DbTarget` excludes password from Debug).

Rotation is a documented, rehearsed procedure — not an ad-hoc edit. Every
rotation entry below states what the secret unlocks, the rotation steps,
and the verification that proves the new credential live before the old
one is revoked.

## Inventory — what exists, where it lives

| Secret | Used for | Holds | Blast radius if leaked |
| --- | --- | --- | --- |
| `JWT_SIGNING_SECRET` | session token verify/sign (HS256), `POST /dev/token` mint, local `mint_session_token` | process env + local `<data>/local-signing-secret` (0600) | forge any session — full impersonation |
| `GLOBAL_CATALOG_*` user+password | catalog DB (tenants/users/assignments/routing) | env | identity + authorization plane |
| `TENANT_POOL_*` user+password | all tenant data on the pool | env | every tenant's books |
| `AUTH_SERVICE_ISSUER_URL` (+JWKS path) | external token verification | env | auth bypass via false issuer |
| `AZURE_OPENAI_API_KEY` | copilot inference | env (`LMSettings.params` — names only in Debug) | provider abuse + cost |
| `LEDGERMIND_CLOUD_TOKEN` / `cloud-session.json` | hosted copilot bearer | env + data dir file | hosted cloud session hijack |
| `AZURE_STORAGE_ACCOUNT_KEY` | media/vault objects | env | tenant documents |
| `local-signing-secret` | local-mode sessions | `<LEDGERMIND_DATA_DIR>` file, mode 0600 | local session forge |
| `REDIS_URL` (if carrying auth) | chat fan-out transport | env | pub/sub injection |

Principles already enforced in code: `DbTarget` Debug prints
`<redacted>`; `LMSettings` Debug lists param NAMES only; no secret appears
in domain events (opaque refs); fixtures/tests never embed real
credentials.

## Rotation procedures

### 1. JWT signing secret

Acceptable downtime posture: HS256 symmetric verify — every active session
token validates against ONE secret, so rotation invalidates all sessions.
Plan a maintenance window or a dual-verify window.

1. Generate the new secret (≥32 bytes, CSPRNG; never hand-typed).
2. Deploy `JWT_SIGNING_SECRET=<new>` to all instances — rolling restart
   per `drain-restart-health.md`.
3. Verify: a freshly minted token (dev: `POST /dev/token` where enabled)
   authenticates; a pre-rotation token is rejected.
4. Revoke/retire the old value from the secret store.

Local mode: delete `<LEDGERMIND_DATA_DIR>/local-signing-secret` only after
confirming the runtime regenerates it on next boot with mode 0600.

### 2. Catalog + pool database credentials

Zero-downtime Postgres credential rotation:

1. `CREATE ROLE lm_new LOGIN PASSWORD '<new>'; GRANT` same as current
   (or `ALTER ROLE` in place on a maintenance window).
2. Deploy `*_USER`/`*_PASSWORD` = new to all instances; rolling restart.
3. Verify: readiness check passes; `pg_stat_activity` shows new-role
   connections only; `seaql_migrations` bootstrap runs clean.
4. `DROP ROLE`/`ALTER ROLE ... PASSWORD` the old credential.

Both `GLOBAL_CATALOG_*` and `TENANT_POOL_*` are fail-fast at boot — a
wrong value surfaces immediately on the first restarted instance; keep
one instance back until verified.

### 3. Azure OpenAI provider key

1. Issue the new key in Azure.
2. Deploy `AZURE_OPENAI_API_KEY=<new>`; restart copilot-bearing instances.
   (`COPILOT_LM_PROVIDER=mock` deployments skip this entirely.)
3. Verify: `load_lm_settings()` resolves; one copilot suggest call
   returns.
4. Rotate the key out of Azure.

### 4. Media/vault storage key

1. New `AZURE_STORAGE_ACCOUNT_KEY` (or storage key rotation on the
   account).
2. Deploy + rolling restart.
3. Verify: upload + download round-trip on a test tenant.
4. Rotate the old key.

### 5. Hosted cloud session token (local mode)

1. Disconnect (`cloud-session.json` removed / `unbind_lm`).
2. Reconnect flow mints a new `LEDGERMIND_CLOUD_TOKEN` + file.
3. Verify: hosted copilot call succeeds; file perms 0600.

### 6. `REDIS_URL` credential

1. New Redis ACL/user.
2. Deploy + restart; verify chat bridge publish/subscribe once the
   subscriber loop lands (see `drain-restart-health.md` F-03).

## Verification checklist — after ANY rotation

- [ ] All instances booted on the new credential (no `Settings`/
      `PersistenceConfigError` boot failures in logs).
- [ ] No occurrence of the old value in configs, env files, CI secrets,
      container images, or docs — including this file's examples (never
      paste real values anywhere).
- [ ] Old credential revoked at the issuer **after** verification —
      never before.
- [ ] Rotation recorded in the change log: what, when, which instances,
      verification evidence (command + result), who approved.
- [ ] A read of `pg_stat_activity`/logs confirms no process still holds
      the old credential.

## Recurring hygiene

- Rotate `JWT_SIGNING_SECRET` and DB credentials on a scheduled cadence
  and on any suspected exposure — immediately on any confirmed leak.
- Never embed secrets in fixtures, goldens, evidence files, or tickets
  (§19.2).
- Secrets in env vars only; the codebase has no secret files other than
  the local-mode 0600 signing secret.
- Readiness/health surfaces must never echo DSNs, secrets, or token
  material (§19.3 — the readiness contract is versioned-state, not
  configuration disclosure).
