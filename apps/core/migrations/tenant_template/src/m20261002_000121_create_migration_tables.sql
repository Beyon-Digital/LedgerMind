-- Finance OS migration operator — per-tenant ledger + classification map +
-- parity reports (handoff §18). Applied with SET LOCAL search_path to the
-- tenant schema; all names intentionally unqualified and idempotent.
--
-- Design contract:
--  * migration_operations is the durable operation ledger (P03 resume
--    pattern: state + completed_steps + explicit version).
--  * migration_event_map is the deterministic classification ledger —
--    one row per retained source event, written atomically with the book
--    projection it explains, so an interrupted batch leaves NO partial or
--    duplicated postings (§18.2 deterministic mapped ids).
--  * migration_parity_reports is the gate record — activation flips only
--    while the latest report is PASS.
--  * Nothing here is ever destructively contracted: no DROP of populated
--    tables, no TRUNCATE of live projections, no delete of posted rows.

CREATE TABLE IF NOT EXISTS migration_operations (
    operation_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    kind VARCHAR(31) NOT NULL,
    migration_key VARCHAR(63) NOT NULL,
    state VARCHAR(31) NOT NULL DEFAULT 'PLANNED',
    resume_state VARCHAR(31),
    completed_steps TEXT[] NOT NULL DEFAULT '{}',
    book_id UUID,
    batch_size INTEGER NOT NULL,
    source_high_water BIGINT NOT NULL DEFAULT 0,
    plan_source_digest TEXT,
    source_cursor BIGINT NOT NULL DEFAULT 0,
    batches_completed BIGINT NOT NULL DEFAULT 0,
    driver_epoch BIGINT NOT NULL DEFAULT 0,
    processed_count BIGINT NOT NULL DEFAULT 0,
    mapped_count BIGINT NOT NULL DEFAULT 0,
    accounted_count BIGINT NOT NULL DEFAULT 0,
    unsupported_count BIGINT NOT NULL DEFAULT 0,
    needs_review_count BIGINT NOT NULL DEFAULT 0,
    latest_parity_report_id UUID,
    latest_parity_state VARCHAR(7),
    replay_principal_id UUID,
    activated_command_id UUID,
    failure_code VARCHAR(63),
    failure_reason TEXT,
    activated_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, kind, migration_key),
    CHECK (kind <> ''),
    CHECK (migration_key <> ''),
    CHECK (batch_size > 0),
    CHECK (state IN (
        'PLANNED', 'EXPANDED', 'BACKFILLING', 'BACKFILLED',
        'VERIFIED', 'ACTIVATED', 'FAILED', 'ROLLED_BACK')),
    CHECK (resume_state IS NULL OR resume_state IN (
        'PLANNED', 'EXPANDED', 'BACKFILLING', 'BACKFILLED',
        'VERIFIED', 'ACTIVATED', 'FAILED', 'ROLLED_BACK'))
);
CREATE INDEX IF NOT EXISTS idx_migration_operations_entity
    ON migration_operations (entity_id, state);

CREATE TABLE IF NOT EXISTS migration_event_map (
    source_event_id UUID PRIMARY KEY,
    operation_id UUID NOT NULL
        REFERENCES migration_operations (operation_id),
    disposition VARCHAR(15) NOT NULL,
    journal_id UUID,
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    mapped_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (disposition IN
        ('MAPPED', 'ACCOUNTED', 'UNSUPPORTED', 'NEEDS_REVIEW')),
    CHECK (disposition <> 'MAPPED' OR journal_id IS NOT NULL)
);
CREATE INDEX IF NOT EXISTS idx_migration_event_map_operation
    ON migration_event_map (operation_id, disposition);

CREATE TABLE IF NOT EXISTS migration_parity_reports (
    report_id UUID PRIMARY KEY,
    operation_id UUID NOT NULL
        REFERENCES migration_operations (operation_id),
    seq BIGINT NOT NULL,
    state VARCHAR(4) NOT NULL,
    source_high_water BIGINT NOT NULL,
    checks JSONB NOT NULL,
    source_digest TEXT NOT NULL,
    projection_digest TEXT NOT NULL,
    evidence_id UUID,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (operation_id, seq),
    CHECK (state IN ('PASS', 'FAIL'))
);
CREATE INDEX IF NOT EXISTS idx_migration_parity_reports_operation
    ON migration_parity_reports (operation_id, seq DESC);

-- Service-principal commands (the §18.2 replay principal) write receipts
-- and audit rows: 'SERVICE_PRINCIPAL' is 17 chars and the P06 columns were
-- VARCHAR(16). Widening to the catalog's VARCHAR(24) convention is purely
-- additive — no rewrite, no data change, safe to re-run.
ALTER TABLE command_receipts ALTER COLUMN principal_kind TYPE VARCHAR(24);
ALTER TABLE command_audit_events ALTER COLUMN principal_kind TYPE VARCHAR(24);

-- ============================================================================
-- HC08 operator protocol — extended states, write fence, quiesce checkpoints,
-- recovery sets, cutover approval binding, post-activation evidence.
-- ============================================================================

-- Extend the lifecycle CHECK for the §7 operator protocol. Idempotent:
-- drop-and-recreate keeps both fresh and previously-migrated tenants correct.
-- Column widths widen for the longer §7 names (APPROVED_FOR_CUTOVER = 19).
ALTER TABLE migration_operations ALTER COLUMN state TYPE VARCHAR(31);
ALTER TABLE migration_operations ALTER COLUMN resume_state TYPE VARCHAR(31);
ALTER TABLE migration_operations DROP CONSTRAINT IF EXISTS migration_operations_state_check;
ALTER TABLE migration_operations
    ADD CONSTRAINT migration_operations_state_check CHECK (state IN (
        'PLANNED','PREFLIGHTED','QUIESCED','EXPANDED','BACKFILLING','BACKFILLED',
        'VERIFIED','APPROVED_FOR_CUTOVER','ACTIVATED','FAILED','ROLLED_BACK'));
ALTER TABLE migration_operations DROP CONSTRAINT IF EXISTS migration_operations_resume_state_check;
ALTER TABLE migration_operations
    ADD CONSTRAINT migration_operations_resume_state_check CHECK (
        resume_state IS NULL OR resume_state IN (
        'PLANNED','PREFLIGHTED','QUIESCED','EXPANDED','BACKFILLING','BACKFILLED',
        'VERIFIED','APPROVED_FOR_CUTOVER','ACTIVATED','FAILED','ROLLED_BACK'));

-- The fence ledger — trigger-level enforcement reads THIS table, so a
-- process that ignores a flag (or runs an older binary) still cannot write.
CREATE TABLE IF NOT EXISTS migration_fences (
    entity_id UUID PRIMARY KEY REFERENCES legal_entity_profile (entity_id),
    mode VARCHAR(15) NOT NULL,
    operation_id UUID REFERENCES migration_operations (operation_id),
    watermarks JSONB NOT NULL DEFAULT '{}'::jsonb,
    fence_epoch BIGINT NOT NULL DEFAULT 0,
    installed_by UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    version BIGINT NOT NULL DEFAULT 1,
    CHECK (mode IN ('QUIESCED','RETIRED','LIFTED'))
);

-- Durable checkpoint of accepted work still live when the fence engaged.
CREATE TABLE IF NOT EXISTS migration_quiesced_work (
    work_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    fence_epoch BIGINT NOT NULL,
    job_id UUID NOT NULL,
    handler VARCHAR(64) NOT NULL,
    state_at_quiesce VARCHAR(15) NOT NULL,
    input JSONB NOT NULL DEFAULT '{}'::jsonb,
    action VARCHAR(24) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (job_id, fence_epoch)
);
CREATE INDEX IF NOT EXISTS ix_migration_quiesced_work_entity
    ON migration_quiesced_work (entity_id, fence_epoch);

-- Preflight dry-run + gate evidence.
CREATE TABLE IF NOT EXISTS migration_preflight_reports (
    report_id UUID PRIMARY KEY,
    operation_id UUID NOT NULL REFERENCES migration_operations (operation_id),
    seq BIGINT NOT NULL,
    state VARCHAR(12) NOT NULL,
    checks JSONB NOT NULL,
    dry_run JSONB NOT NULL,
    source_high_water BIGINT NOT NULL,
    source_digest TEXT NOT NULL,
    schema_head TEXT,
    evidence_id UUID REFERENCES evidence_objects (evidence_id),
    command_id UUID NOT NULL REFERENCES command_receipts (command_id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (operation_id, seq),
    CHECK (state IN ('PASS','NEEDS_REVIEW','BLOCKED'))
);

-- Coherent recovery-set manifests (secrets-free) + rehearsal verdicts.
CREATE TABLE IF NOT EXISTS migration_recovery_sets (
    set_id UUID PRIMARY KEY,
    operation_id UUID NOT NULL REFERENCES migration_operations (operation_id),
    seq BIGINT NOT NULL,
    state VARCHAR(15) NOT NULL,
    manifest JSONB NOT NULL,
    manifest_digest TEXT NOT NULL,
    evidence_id UUID REFERENCES evidence_objects (evidence_id),
    command_id UUID NOT NULL REFERENCES command_receipts (command_id),
    rehearsed_at TIMESTAMPTZ,
    rehearsal_count BIGINT NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (operation_id, seq),
    CHECK (state IN ('RECORDED','REHEARSED_PASS','REHEARSED_FAIL'))
);

-- Operator cutover consent bound to exact inputs (§7.6).
CREATE TABLE IF NOT EXISTS migration_approvals (
    approval_row_id UUID PRIMARY KEY,
    operation_id UUID NOT NULL REFERENCES migration_operations (operation_id),
    seq BIGINT NOT NULL,
    approval_id UUID NOT NULL,
    bound_digest TEXT NOT NULL,
    source_high_water BIGINT NOT NULL,
    source_digest TEXT NOT NULL,
    parity_report_id UUID NOT NULL REFERENCES migration_parity_reports (report_id),
    schema_head TEXT,
    build_id TEXT NOT NULL,
    op_version BIGINT NOT NULL,
    command_id UUID NOT NULL REFERENCES command_receipts (command_id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (operation_id, seq)
);

-- §7.3 reconciliation scan over parked effects + quarantined inbox rows.
CREATE TABLE IF NOT EXISTS migration_external_reports (
    report_id UUID PRIMARY KEY,
    operation_id UUID NOT NULL REFERENCES migration_operations (operation_id),
    seq BIGINT NOT NULL,
    state VARCHAR(12) NOT NULL,
    findings JSONB NOT NULL,
    command_id UUID NOT NULL REFERENCES command_receipts (command_id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (operation_id, seq),
    CHECK (state IN ('CLEAN','PARKED','NEEDS_REVIEW'))
);

-- Post-activation verification evidence (§7.8).
CREATE TABLE IF NOT EXISTS migration_postcheck_reports (
    report_id UUID PRIMARY KEY,
    operation_id UUID NOT NULL REFERENCES migration_operations (operation_id),
    seq BIGINT NOT NULL,
    state VARCHAR(4) NOT NULL,
    checks JSONB NOT NULL,
    evidence_id UUID REFERENCES evidence_objects (evidence_id),
    command_id UUID NOT NULL REFERENCES command_receipts (command_id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (operation_id, seq),
    CHECK (state IN ('PASS','FAIL'))
);

-- ---------------------------------------------------------------------------
-- Write fence (§7.2/§7.7): BEFORE-triggers on the authoritative tables.
-- QUIESCED  — every financial write is refused unless the transaction set
--             migration.replay_bypass='on' (the backfill UoW does exactly
--             that, via set_config(...,true); the flag never escapes the tx).
-- RETIRED   — canonical is live: legacy projection surfaces stay fenced;
--             events inserts must carry metadata.runtime='canonical'.
-- The most restrictive ACTIVE mode wins (QUIESCED before RETIRED); LIFTED
-- rows are inactive — a lift can never mask another entity's live fence.
-- ---------------------------------------------------------------------------
CREATE OR REPLACE FUNCTION migration_write_fence() RETURNS trigger AS $$
DECLARE
    f_mode text;
    f_bypass text;
BEGIN
    f_bypass := current_setting('migration.replay_bypass', true);
    -- Schema-pinned lookup: the fence must resolve inside the trigger's own
    -- schema, never the caller's search_path — a client that skips the
    -- routing SET cannot dodge or misresolve it.
    EXECUTE format('SELECT mode FROM %I.migration_fences
        WHERE mode IN (''QUIESCED'',''RETIRED'')
        ORDER BY CASE mode WHEN ''QUIESCED'' THEN 0 ELSE 1 END, created_at DESC
        LIMIT 1', TG_TABLE_SCHEMA) INTO f_mode;
    IF f_mode IS NULL THEN
        RETURN NEW;
    END IF;
    IF f_mode = 'QUIESCED' THEN
        IF f_bypass = 'on' THEN
            RETURN NEW;
        END IF;
        RAISE EXCEPTION 'migration_write_fenced:%', TG_TABLE_NAME;
    END IF;
    -- RETIRED
    IF TG_ARGV[0] = 'legacy_projection' THEN
        RAISE EXCEPTION 'migration_write_retired:%', TG_TABLE_NAME;
    ELSIF TG_ARGV[0] = 'events' THEN
        IF (NEW.metadata->>'runtime') IS DISTINCT FROM 'canonical' THEN
            RAISE EXCEPTION 'migration_write_retired:events';
        END IF;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_migration_fence_events ON events;
CREATE TRIGGER trg_migration_fence_events BEFORE INSERT ON events
    FOR EACH ROW EXECUTE FUNCTION migration_write_fence('events');
DROP TRIGGER IF EXISTS trg_migration_fence_projected ON projected_ledger_entries;
CREATE TRIGGER trg_migration_fence_projected BEFORE INSERT ON projected_ledger_entries
    FOR EACH ROW EXECUTE FUNCTION migration_write_fence('legacy_projection');
DROP TRIGGER IF EXISTS trg_migration_fence_tax ON tax_postings;
CREATE TRIGGER trg_migration_fence_tax BEFORE INSERT ON tax_postings
    FOR EACH ROW EXECUTE FUNCTION migration_write_fence('legacy_projection');
DROP TRIGGER IF EXISTS trg_migration_fence_coa ON chart_of_accounts;
CREATE TRIGGER trg_migration_fence_coa BEFORE INSERT OR UPDATE ON chart_of_accounts
    FOR EACH ROW EXECUTE FUNCTION migration_write_fence('shared_master');
DROP TRIGGER IF EXISTS trg_migration_fence_book_heads ON book_heads;
CREATE TRIGGER trg_migration_fence_book_heads BEFORE INSERT OR UPDATE ON book_heads
    FOR EACH ROW EXECUTE FUNCTION migration_write_fence('canonical');
DROP TRIGGER IF EXISTS trg_migration_fence_book_journals ON book_journals;
CREATE TRIGGER trg_migration_fence_book_journals BEFORE INSERT OR UPDATE ON book_journals
    FOR EACH ROW EXECUTE FUNCTION migration_write_fence('canonical');
DROP TRIGGER IF EXISTS trg_migration_fence_book_lines ON book_journal_lines;
CREATE TRIGGER trg_migration_fence_book_lines BEFORE INSERT OR UPDATE ON book_journal_lines
    FOR EACH ROW EXECUTE FUNCTION migration_write_fence('canonical');

-- Worker boundary: while QUIESCED, no non-migration job may be enqueued
-- (INSERT) or claimed (UPDATE→LEASED). The migration handler itself and
-- replay-bypassed transactions pass; queue bookkeeping (retry/dead-letter
-- transitions, cancellations) stays open so checkpointed work stays truthful.
CREATE OR REPLACE FUNCTION migration_job_fence() RETURNS trigger AS $$
DECLARE
    f_mode text;
    f_bypass text;
BEGIN
    f_bypass := current_setting('migration.replay_bypass', true);
    EXECUTE format('SELECT mode FROM %I.migration_fences
        WHERE mode IN (''QUIESCED'',''RETIRED'')
        ORDER BY CASE mode WHEN ''QUIESCED'' THEN 0 ELSE 1 END, created_at DESC
        LIMIT 1', TG_TABLE_SCHEMA) INTO f_mode;
    IF f_mode IS DISTINCT FROM 'QUIESCED' THEN
        RETURN NEW;
    END IF;
    IF TG_OP = 'INSERT' THEN
        IF NEW.handler = 'migration.backfill.batch' OR f_bypass = 'on' THEN
            RETURN NEW;
        END IF;
        RAISE EXCEPTION 'migration_write_fenced:jobs_insert';
    END IF;
    IF TG_OP = 'UPDATE' THEN
        IF OLD.handler IS DISTINCT FROM 'migration.backfill.batch'
           AND NEW.state = 'LEASED' AND OLD.state IS DISTINCT FROM 'LEASED'
           AND f_bypass IS DISTINCT FROM 'on' THEN
            RAISE EXCEPTION 'migration_write_fenced:jobs_lease';
        END IF;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_migration_fence_jobs ON jobs;
CREATE TRIGGER trg_migration_fence_jobs BEFORE INSERT OR UPDATE ON jobs
    FOR EACH ROW EXECUTE FUNCTION migration_job_fence();
