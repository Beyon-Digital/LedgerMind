# Backup & restore — self-hosted / local

Normative basis: handoff §18.4 — *"Take and verify restore-capable backups
before production migrations. A backup without a successful restore exercise
is not a tested recovery plan."* §19.4 — documented backup/restore is part of
OSS readiness.

This runbook covers the two physical databases the deployment owns:

| Database | Contents | Holds |
| --- | --- | --- |
| `global_catalog` | `global_catalog` schema: `tenants`, `users`, `tenant_assignments`, routing rows | identity, authorization assignments, tenant → storage mapping |
| `tenant_pool` | one `fin_t_*` schema per STARTUP_POOL tenant + `public` extensions | every tenant's books, journals, events, jobs, receipts, documents |

Both must be backed up and restored **as a pair**. Restoring `tenant_pool`
without the matching `global_catalog` (or vice versa) leaves tenants whose
identity/authorization state disagrees with their data — the rehearsal proof
round-trips them together for exactly this reason.

SILO tenants (own database per tenant) follow the same procedure per silo
DSN; they are not covered by the pooled rehearsal below.

## What the proof guarantees

`apps/core/tests-container/tests/finance_operations.rs`
`restore_rehearsal_recovers_every_table_and_the_tenant_stays_usable` executes
this whole runbook end-to-end on `postgres:11-alpine` testcontainers:

1. Seed real state: committed journal (`book_journals`, `events`,
   `command_receipts`), a QUEUED `jobs` row, a staged `outbox_events` row,
   catalog `users`/`tenant_assignments`.
2. `pg_dump --format=custom` both databases inside the source container.
3. `pg_restore --exit-on-error` both archives into a **second, clean
   container** — not the same server.
4. Row-for-row equality on **every** base table in both databases
   (per-table `COUNT(*)` + ordered `md5` row digest).
5. Recovery acceptance on the restored deployment: the tenant resolves, the
   posting's idempotency key replays byte-for-byte (never re-executes), a
   fresh journal commits, and the restored queued job drains on a new
   worker instance.

Anything this runbook tells you to check by hand, the test already checks
on every run.

## Backup procedure

Take a backup before every production migration, every upgrade, and on a
schedule matching the accepted data-loss window. Point-in-time recovery
(PITR via WAL archiving) is the stronger production posture; the
dump/restore pair below is the documented, rehearsed minimum that works on
a stock self-hosted PostgreSQL.

```bash
# Logical dumps — version-matched or newer pg_dump.
pg_dump --host <pg> -U <user> --format=custom --no-owner --no-privileges \
  --file catalog.dump --dbname global_catalog
pg_dump --host <pg> -U <user> --format=custom --no-owner --no-privileges \
  --file pool.dump --dbname tenant_pool
```

Rules:

- **Dump both databases in one exercise.** Record the dump timestamps,
  server version, `pg_dump --version`, archive sizes, and a checksum
  (`sha256sum *.dump`) in the change ticket.
- Keep dumps **off the database host** (§18.4: evidence and operator
  instructions live outside the database being migrated). Treat them as
  credential-bearing artifacts — they contain full tenant data.
- The archive does **not** carry the `media` object store (local
  `MEDIA_STORAGE_ROOT` or `AZURE_STORAGE_ACCOUNT_*`). Back that store up
  independently per `deployment-runbook.md §Media`.
- `--no-owner --no-privileges` keeps the archive portable across role names;
  the restore user must own the target databases and be able to create the
  extensions the template uses (`uuid-ossp`, `pgcrypto`).

## Restore rehearsal (the required exercise)

Run this on a scratch server on a schedule, and always before a migration
or upgrade claims a tested recovery path.

```bash
createdb --host <scratch> -U <user> global_catalog
createdb --host <scratch> -U <user> tenant_pool
pg_restore --host <scratch> -U <user> --exit-on-error \
  --dbname global_catalog catalog.dump
pg_restore --host <scratch> -U <user> --exit-on-error \
  --dbname tenant_pool pool.dump
```

Then verify — the container proof does all four of these:

1. **Completeness** — for every base table outside `pg_catalog` /
   `information_schema`, `COUNT(*)` and the ordered row digest match the
   source. Script used by the proof:

   ```sql
   SELECT COUNT(*)::text,
          COALESCE(md5(string_agg(rh, '' ORDER BY rh)), '')
   FROM (SELECT md5(t::text) AS rh FROM "<schema>"."<table>" t) q;
   ```

2. **Identity resolves** — the catalog `users`/`tenant_assignments` and the
   tenant schema's identity rows restore, so `resolve_rest` produces the
   same `ResolvedExecutionContext`.
3. **Idempotency survives** — reposting the pre-backup posting's
   `idempotency_key` replays the recorded outcome byte-for-byte; it must
   never re-execute (the restored `command_receipts` + `events` prove it).
4. **Work survives** — jobs that were QUEUED at backup time are claimable
   and complete on a worker of the recovered deployment; staged outbox
   events/deliveries restore and drain.

Record the rehearsal (timestamp, dump checksums, table counts, result) in
the change ticket. A backup that has never been restored **is not** a
recovery plan (§18.4).

## Failure handling

- `pg_restore` non-zero exit / `--exit-on-error` trips: do not proceed.
  Common causes — extension missing in the target image (`CREATE EXTENSION`
  needs the contrib package), role privileges, disk space, a dump taken by
  a `pg_dump` older than the server (upgrade `pg_dump`, never the reverse).
- Digest mismatch on a table: restore is incomplete — investigate before
  touching the source; the dump may be truncated or the target already
  written to.
- Never "repair" divergence by deleting rows on the source to match the
  backup (§18.4 — never delete posted rows; use forward repair).

## Retention + inventory checklist

- [ ] Nightly logical dump of both databases + checksums recorded.
- [ ] Monthly restore rehearsal onto scratch capacity — with the four
      verification steps above executed, not described.
- [ ] Dumps expire per data-retention policy; tenant data never sits in an
      unencrypted bucket.
- [ ] Media/object-store backup verified in the same exercise.
- [ ] Before every migration/upgrade: fresh dump + successful rehearsal on
      the exact archive that would be used for rollback.
